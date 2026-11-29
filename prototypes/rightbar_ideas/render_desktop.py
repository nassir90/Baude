#!/usr/bin/env python3
"""Four right bar navigation studies, drawn with GTK and libadwaita widgets."""
import os
import sys

import gi
gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, GLib, Gtk

PAGES = ["Meta", "Memory", "Browser", "Tasks", "Subagents", "Processes",
         "Side questions", "Artifacts", "Files", "Git", "Signal"]
OUT = sys.argv[1] if len(sys.argv) > 1 else "/tmp/rightbar-desktop"
os.makedirs(OUT, exist_ok=True)


def label(text, css=None, **kw):
    w = Gtk.Label(label=text, xalign=0, **kw)
    if css:
        w.add_css_class(css)
    return w


def button(text, icon=None):
    w = Gtk.Button(label=text)
    if icon:
        w.set_icon_name(icon)
    return w


def row(text, detail=None, icon=None):
    box = Gtk.Box(spacing=10, margin_start=10, margin_end=10, margin_top=9, margin_bottom=9)
    if icon:
        box.append(Gtk.Image.new_from_icon_name(icon))
    words = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, hexpand=True)
    words.append(label(text))
    if detail:
        words.append(label(detail, "dim-label"))
    box.append(words)
    return box


def listbox(items):
    b = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE)
    b.add_css_class("boxed-list")
    for item in items:
        b.append(row(*item) if isinstance(item, tuple) else row(item))
    return b


def page_header(title, detail):
    top = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, margin_start=12, margin_end=12,
                  margin_top=14, margin_bottom=10)
    top.append(label(title, "title-3"))
    top.append(label(detail, "dim-label", wrap=True))
    return top


def desktop_panel(kind):
    panel = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6, width_request=330)
    panel.add_css_class("right-panel")
    if kind == "groups":
        stack = Adw.ViewStack()
        for name, icon in [("Work", "view-list-symbolic"), ("Explore", "folder-symbolic"),
                           ("Activity", "utilities-terminal-symbolic")]:
            p = stack.add_titled(Gtk.Box(), name.lower(), name)
            p.set_icon_name(icon)
        panel.append(Adw.ViewSwitcher(stack=stack, policy=Adw.ViewSwitcherPolicy.NARROW,
                                      margin_top=6, margin_bottom=6, halign=Gtk.Align.CENTER))
        panel.append(page_header("Work", "The pages you use to work with this chat"))
        panel.append(listbox([("Meta", "The helper for this chat", "baude-meta-symbolic"),
                              ("Memory", "This Bot's notes", "document-edit-symbolic"),
                              ("Tasks", "Scripts and schedules", "alarm-symbolic"),
                              ("Subagents", "2 open", "system-users-symbolic")]))
        panel.append(label("Explore  ·  Browser, Files, Git, Artifacts", "dim-label", margin_start=15,
                           margin_top=10))
    elif kind == "pins":
        top = Gtk.Box(spacing=6, margin_start=8, margin_end=8, margin_top=7)
        for text in ["Meta", "Files", "Tasks"]:
            top.append(button(text))
        top.append(button("More ▾"))
        panel.append(top)
        panel.append(page_header("Files", "Pinned pages stay here; the rest live in More"))
        panel.append(listbox([("Pin this page", "Keep it in the bar", "starred-symbolic"),
                              ("Current folder", "~/projects/Baude", "folder-symbolic")]))
        panel.append(label("More pages", "heading", margin_start=15, margin_top=14))
        panel.append(listbox([("Browser", "", "web-browser-symbolic"),
                              ("Processes", "1 running", "utilities-terminal-symbolic"),
                              ("Side questions", "", "dialog-question-symbolic"),
                              ("Artifacts", "", "folder-download-symbolic")]))
    elif kind == "context":
        panel.append(page_header("Here now", "Pages follow what is happening in this chat"))
        panel.append(listbox([("Subagents", "2 working", "system-users-symbolic"),
                              ("Processes", "1 running", "utilities-terminal-symbolic"),
                              ("Browser", "Last used 2 min ago", "web-browser-symbolic")]))
        panel.append(label("Always available", "heading", margin_start=15, margin_top=16))
        panel.append(listbox([("Meta", "", "baude-meta-symbolic"),
                              ("All pages…", "11 pages", "view-grid-symbolic")]))
        panel.append(label("Quiet pages return when relevant", "dim-label", margin_start=15, margin_top=15))
    else:
        top = Gtk.Box(spacing=8, margin_start=8, margin_end=8, margin_top=8)
        top.append(button("⌕  Pages…"))
        top.append(label("Files  ▾", "heading", hexpand=True))
        panel.append(top)
        panel.append(page_header("Jump to a page", "Search or type a shortcut from anywhere"))
        search = Gtk.SearchEntry(placeholder_text="Find a page…", margin_start=12, margin_end=12)
        search.set_text("fi")
        panel.append(search)
        panel.append(listbox([("Files", "⌘1", "folder-symbolic"),
                              ("Artifacts", "Shared in this chat", "folder-download-symbolic"),
                              ("Git", "Branch history", "media-playlist-shuffle-symbolic")]))
        panel.append(label("Recent: Tasks  ·  Browser  ·  Memory", "dim-label", margin_start=15, margin_top=14))
    return panel


def scene(app, kind):
    win = Adw.ApplicationWindow(application=app, title="Baude", default_width=800, default_height=520)
    whole = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL)
    chat = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, hexpand=True)
    chat.append(label("Baude", "title-2", margin_start=18, margin_top=14))
    chat.append(label("Right bar ideas", "dim-label", margin_start=18, margin_top=5))
    chat.append(label("I can look through the available pages here.", margin_start=18, margin_top=170,
                      wrap=True))
    chat.append(label("The conversation keeps its full width until you open the bar.", "dim-label",
                      margin_start=18, margin_top=14, wrap=True))
    whole.append(chat)
    whole.append(Gtk.Separator(orientation=Gtk.Orientation.VERTICAL))
    whole.append(desktop_panel(kind))
    win.set_content(whole)
    win.present()
    return win


def capture(win, kind):
    snap = Gtk.Snapshot()
    Gtk.WidgetPaintable.new(win).snapshot(snap, win.get_width(), win.get_height())
    win.get_native().get_renderer().render_texture(snap.to_node(), None).save_to_png(
        os.path.join(OUT, f"{kind}-desktop.png"))


def on_activate(app):
    kinds = iter(["groups", "pins", "context", "launcher"])

    def next_one(old=None):
        if old:
            old.close()
        try:
            kind = next(kinds)
        except StopIteration:
            app.quit()
            return False
        win = scene(app, kind)
        GLib.timeout_add(450, lambda: (capture(win, kind), next_one(win), False)[-1])
        return False

    next_one()


app = Adw.Application(application_id="dev.baude.RightbarIdeas")
app.connect("activate", on_activate)
app.run([])
