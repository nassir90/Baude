"""subscriptionparts — a subscription's usage as Baude draws it (Settings → Subscriptions' rows and ☰'s usage row; the
phone's SubscriptionParts.kt the same): each limit its short name (5h, Week), when it resets, and the context bar with
its percentage at its start; Antigravity's under a heading for each kind of model."""
import time

from gi.repository import Gio, GLib, Gtk, Pango

from baudelib import wording
from chatparts import ContextMeter, meter_levels


def clock_24h():
    """Whether the desktop shows the time of day on a 24-hour clock: its own setting where it has one, else its locale's."""
    source = Gio.SettingsSchemaSource.get_default()
    if source is not None and source.lookup("org.gnome.desktop.interface", True) is not None:
        setting = Gio.Settings.new("org.gnome.desktop.interface").get_string("clock-format")
        if setting in ("12h", "24h"):
            return setting == "24h"
    return not GLib.DateTime.new_now_local().format("%p")


def limit_label(key, name, resets):
    """A limit's name over its bar, with when it resets in the viewer's local time and clock: Five Hour Limit (Resets
    3:00 PM), Weekly Limit (Resets Friday 3:00 PM), or just the time where it resets today."""
    if resets is None:
        return name
    when = GLib.DateTime.new_from_unix_local(int(resets))
    time = when.format("%H:%M" if clock_24h() else "%-I:%M %p")
    today = when.format("%Y-%m-%d") == GLib.DateTime.new_now_local().format("%Y-%m-%d")
    day = when.format("%A")
    if key == "five_hour":
        return wording.say("subscriptions.five_hour_limit", time=time)
    if key == "seven_day":
        return wording.say("subscriptions.weekly_limit_today", time=time) if today else \
            wording.say("subscriptions.weekly_limit", day=day, time=time)
    return wording.say("subscriptions.other_limit_today", name=name, time=time) if today else \
        wording.say("subscriptions.other_limit", name=name, day=day, time=time)


def usage_meter(fraction, text):
    """A limit as the context bar: used fraction of it, text (its percentage) at its start (on the fill most of the
    time), amber past 60%, red past 85%, as wide as it's given."""
    bar = meter_levels(ContextMeter(start=True, min_value=0, max_value=1, value=max(0.0, min(1.0, fraction)),
                                    hexpand=True, valign=Gtk.Align.CENTER))
    bar.set_text(text)
    return bar


FAMILIES = (("gemini_", "subscriptions.neon"), ("claude_gpt_", "report.claude"))  # (Antigravity's limits: its models' kinds)


def resets_in(resets):
    """How long till a limit resets (seconds since 1970) said short: resets in 40m, 1h 12m, 4h, 3d; None where it's
    past or not known."""
    if not isinstance(resets, (int, float)) or resets <= time.time():
        return None
    secs = int(resets - time.time())
    if secs >= 86400:
        span = wording.say("time.days", n=secs // 86400)
    elif secs >= 3 * 3600:
        span = wording.say("time.hours", n=secs // 3600)
    elif secs >= 3600:
        span = wording.say("time.hours_minutes", hours=secs // 3600, minutes=secs % 3600 // 60)
    else:
        span = wording.say("time.minutes", n=max(1, secs // 60))
    return wording.say("subscriptions.resets_in", time=span)


def short_name(key, name):
    """A limit's name in a ledger row: 5h, Week (whoever's windows they are), else its own."""
    if key.endswith(("five_hour", "5_hour")):
        return wording.say("subscriptions.five_hour")
    if key.endswith(("seven_day", "7_day")):
        return wording.say("subscriptions.week")
    return name


def limit_lines(grid, read, as_of=None, columns=2, narrow=None):
    """read (a subscription's limits [(key, name, percent, resets)], an Antigravity subscription's {limits, tracked},
    or what to say instead) drawn into grid (a Subscriptions row's, two to a line; ☰'s usage row's, one: columns):
    its limits, each its short name, when it
    resets at the right (its full time as the tip), the context bar under them with its percentage (Antigravity's
    under a heading for each kind of model: FAMILIES); its reported cost dim; Last update <how long ago> dim where
    they're as its chats' turns last said them (as_of). narrow (☰'s: its width in characters): a name cut with … where it
    doesn't fit, what's said instead wrapped within it. The limits drawn, back."""
    while (child := grid.get_first_child()) is not None:
        grid.remove(child)
    tracked = None
    if isinstance(read, dict):
        tracked = read.get("tracked") if "tracked" in read else read
        read = read.get("limits") or []
    if not isinstance(read, list):
        grid.attach(Gtk.Label(label=read or wording.say("subscriptions.checking"), xalign=0, halign=Gtk.Align.START,
                              css_classes=["dim-label"], **({"wrap": True, "max_width_chars": narrow} if narrow else
                                                            {"ellipsize": Pango.EllipsizeMode.END})), 0, 0, columns, 1)
        return []
    families = [(None, [lim for lim in read if not lim[0].startswith(tuple(f for f, _s in FAMILIES))])] + \
        [(said, [lim for lim in read if lim[0].startswith(prefix)]) for prefix, said in FAMILIES]
    y = 0
    for said, limits in families:
        if not limits:
            continue
        if said is not None:
            grid.attach(Gtk.Label(label=wording.say(said), xalign=0, css_classes=["caption-heading"]), 0, y, columns, 1)
            y += 1
        for i, (key, name, percent, resets) in enumerate(limits):
            cell = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4)
            line = Gtk.Box(spacing=6)
            line.append(Gtk.Label(label=short_name(key, name), xalign=0, hexpand=True, ellipsize=Pango.EllipsizeMode.END,
                                  css_classes=["caption"], **({"max_width_chars": 1} if narrow else {})))
            when = resets_in(resets)
            if when:
                line.append(Gtk.Label(label=when, css_classes=["caption", "dim-label"],
                                      tooltip_text=limit_label(key, name, resets)))
            cell.append(line)
            cell.append(usage_meter(percent / 100, wording.say("subscriptions.usage_percent", percent=f"{percent:g}")))
            grid.attach(cell, i % columns, y + i // columns, 1, 1)
        y += (len(limits) + columns - 1) // columns
    notes = []
    if isinstance(tracked, dict) and isinstance(tracked.get("cost_usd"), (int, float)):
        notes.append(Gtk.Label(label=wording.say("subscriptions.antigravity_cost", cost=f"{tracked['cost_usd']:.4f}"),
                               xalign=0, wrap=True, css_classes=["dim-label", "caption"],
                               **({"max_width_chars": narrow} if narrow else {})))
    if read and as_of is not None:
        from widgets import say_time
        before, _, after = wording.say("subscriptions.last_update", ago="\0").partition("\0")
        notes.append(say_time(Gtk.Label(xalign=0, wrap=True, css_classes=["dim-label", "caption"],
                                        **({"max_width_chars": narrow} if narrow else {})), as_of, before, after))
    for note in notes:
        grid.attach(note, 0, y, columns, 1)
        y += 1
    return list(read)
