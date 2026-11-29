"""inboxreply — an Inbox answer as its asker's told it (baudelib.inbox.answer_said: a <baude-inbox> block), drawn in
its chat as a card, not its markup: the ask's title, the button pressed, the form's values as a table, what the person
wrote, and the ask itself (a task's Bot's, the first time) folded away under The ask."""
import html
import re

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gtk, Pango  # noqa: E402

from baudelib import wording  # noqa: E402

BLOCK = re.compile(r"\A\s*<baude-inbox\b([^>]*)>(.*?)</baude-inbox>\s*\Z", re.S)
ATTR = re.compile(r'([\w-]+)="([^"]*)"')
PART = re.compile(r"<(pressed|field|wrote|ask|dismissed)\b([^>]*)>(.*?)</\1>", re.S)


def parse(text):
    """A <baude-inbox> block's parts ({ask, title, version, task, by, pressed, index, fields: [(name, value)], wrote,
    the_ask}), or None: not one."""
    m = BLOCK.match(text or "")
    if m is None:
        return None
    out = {k: html.unescape(v) for k, v in ATTR.findall(m.group(1))}
    out["fields"] = []
    for tag, attrs, body in PART.findall(m.group(2)):
        a = {k: html.unescape(v) for k, v in ATTR.findall(attrs)}
        body = html.unescape(body.strip("\n"))
        if tag == "pressed":
            out["pressed"], out["index"] = body, a.get("index")
        elif tag == "field":
            out["fields"].append((a.get("label") or a.get("name", ""), body))
        elif tag == "wrote":
            out["wrote"] = body
        elif tag == "dismissed":
            out["dismissed"] = body
        else:
            out["the_ask"] = body
    return out


def card(got):
    """The card: its title (from a task, its name over it), then what was done: the button pressed (as the button it
    was) and the form's values, or the person's words; the ask itself, if it came, folded under The ask."""
    from markdownview import MarkdownView
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, css_classes=["inbox-reply"])
    head = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
    if got.get("task"):
        head.append(Gtk.Label(label=wording.say("inbox_reply.task", task=got["task"]), xalign=0,
                              css_classes=["dim-label", "caption"]))
    head.append(Gtk.Label(label=got.get("title") or "", xalign=0, wrap=True, wrap_mode=Pango.WrapMode.WORD_CHAR,
                          css_classes=["heading"]))
    box.append(head)
    if got.get("pressed"):
        row = Gtk.Box(spacing=8)
        row.append(Gtk.Label(label=wording.say("inbox_reply.pressed"), css_classes=["dim-label"]))
        row.append(Gtk.Label(label=got["pressed"], css_classes=["inbox-reply-button"]))
        if got.get("by"):
            row.append(Gtk.Label(label=wording.say("inbox_reply.by", bot=got["by"]), css_classes=["dim-label"]))
        box.append(row)
    if got["fields"]:
        grid = Gtk.Grid(column_spacing=14, row_spacing=4)
        for i, (name, value) in enumerate(got["fields"]):
            grid.attach(Gtk.Label(label=name, xalign=0, css_classes=["dim-label"]), 0, i, 1, 1)
            grid.attach(Gtk.Label(label=value, xalign=0, selectable=True, wrap=True), 1, i, 1, 1)
        box.append(grid)
    if got.get("wrote"):
        box.append(MarkdownView(got["wrote"]))
    if got.get("dismissed") is not None:
        box.append(Gtk.Label(label=wording.say("inbox_reply.dismissed"), xalign=0, css_classes=["dim-label"]))
    if got.get("the_ask"):
        exp = Gtk.Expander(label=wording.say("inbox_reply.the_ask"))
        exp.set_child(MarkdownView(got["the_ask"]))
        box.append(exp)
    return box
