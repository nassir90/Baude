"""healthlight — the light at a window's top left (BaudeInternal#521, #537): this machine's host's health, quiet in the
header's colour (a warning sign while there's something to look at, the recent-notices sign else), and on a click its
list: Memory pressure, Disk pressure, OOM Killed with its time, the memory the host and its agents take; then Recent,
the notices the app's shown lately (widgets.TOAST_LOG), each with its button still working, to go back to (where a
note was filed, say)."""
import time

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, GLib, Gtk  # noqa: E402

import widgets  # noqa: E402
from baudelib import wording  # noqa: E402

LOOK_MS = 5000  # (the host's health looked at again this often: it's in its info, which every listing brings)
RECENT_MOST = 30


class HealthLight(Gtk.MenuButton):
    """host(): this machine's host (a client Remote, its info's health), or None; machine: its name."""

    def __init__(self, host, machine):
        super().__init__(icon_name="document-open-recent-symbolic", valign=Gtk.Align.CENTER,
                         tooltip_text=wording.say("health.tip"))
        self.add_css_class("flat")
        self.host, self.machine, self.items = host, machine, []
        self.pop = Gtk.Popover(has_arrow=True)
        self.pop.connect("show", lambda *_: self.fill())
        self.set_popover(self.pop)
        self.look()
        source = GLib.timeout_add(LOOK_MS, lambda: self.look() or True)
        self.connect("destroy", lambda *_: GLib.source_remove(source))

    def health(self):
        r = self.host()
        return ((getattr(r, "info", None) or {}).get("health") or {}) if r is not None else {}

    def look(self):
        """The light as the host's health is now: a warning sign while there's something, the notices' sign else."""
        self.items = self.health().get("items") or []
        n = len(self.items)
        self.set_icon_name("dialog-warning-symbolic" if n else "document-open-recent-symbolic")
        self.set_tooltip_text(wording.say("health.tip_items", n=n) if n else wording.say("health.tip"))

    def fill(self):
        """The list, as it is now (on each opening); an OOM kill's report seen, so it goes."""
        health = self.health()
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, margin_top=10, margin_bottom=10,
                      margin_start=10, margin_end=10, width_request=380)
        items = health.get("items") or []
        if items:
            r = self.host()
            name = ((getattr(r, "info", None) or {}).get("name") if r is not None else None) or self.machine
            box.append(heading(wording.say("health.title", host=name)))
            lst = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE)
            lst.add_css_class("boxed-list")
            for item in items:
                lst.append(item_row(item))
            box.append(lst)
            if any(i.get("kind") == "oom" for i in items) and (r := self.host()) is not None:
                r.request({"op": "health_seen", "kind": "oom"})
        mem = health.get("memory") or {}
        if mem.get("total"):
            from telemetryview import said_size
            line = Gtk.Label(label=wording.say("health.memory_line", host=said_size(mem.get("host")),
                                               agents=said_size(mem.get("agents")), total=said_size(mem.get("total"))),
                             xalign=0)
            line.add_css_class("dim-label")
            line.add_css_class("caption")
            box.append(line)
        box.append(heading(wording.say("health.recent")))
        recent = list(reversed(widgets.TOAST_LOG))[:RECENT_MOST]
        if not recent:
            none = Gtk.Label(label=wording.say("health.nothing_yet"), xalign=0)
            none.add_css_class("dim-label")
            box.append(none)
        else:
            lst = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE)
            lst.add_css_class("boxed-list")
            for when, words, toast in recent:
                lst.append(notice_row(when, words, toast, self.pop))
            scroll = Gtk.ScrolledWindow(child=lst, hscrollbar_policy=Gtk.PolicyType.NEVER, propagate_natural_height=True,
                                        max_content_height=360)
            box.append(scroll)
        self.pop.set_child(box)


def heading(text):
    label = Gtk.Label(label=text, xalign=0)
    label.add_css_class("heading")
    return label


def item_row(item):
    kind = item.get("kind")
    if kind == "memory":
        title = wording.say("health.memory_pressure")
        sub = wording.say("health.memory_critical" if item.get("level") == "critical" else "health.memory_warning")
    elif kind == "disk":
        from telemetryview import said_size
        title, sub = wording.say("health.disk_pressure"), wording.say("health.disk_free", free=said_size(item.get("free")))
    else:
        at = item.get("at")
        title = wording.say("health.oom", time=time.strftime("%H:%M", time.localtime(at)) if at else "")
        sub = wording.say("health.oom_said")
    row = Adw.ActionRow(title=title, subtitle=sub, use_markup=False)
    row.add_prefix(Gtk.Image.new_from_icon_name("drive-harddisk-symbolic" if kind == "disk" else "dialog-warning-symbolic"))
    return row


def notice_row(when, words, toast, pop):
    """A notice in Recent: its words, when, and its button (Copy, Open…) still working."""
    today = time.localtime(when)[:3] == time.localtime()[:3]
    row = Adw.ActionRow(title=words, subtitle=time.strftime("%H:%M" if today else "%-d %b, %H:%M", time.localtime(when)),
                        use_markup=False)
    row.set_title_lines(3)
    label = toast.get_button_label()
    if label:
        btn = Gtk.Button(label=label, valign=Gtk.Align.CENTER)
        btn.add_css_class("flat")

        def pressed(_b):
            pop.popdown()
            if toast.get_action_name():  # (its action's, as the toast's own button runs it)
                pop.activate_action(toast.get_action_name(), toast.get_action_target_value())
            else:
                toast.emit("button-clicked")
        btn.connect("clicked", pressed)
        row.add_suffix(btn)
    return row
