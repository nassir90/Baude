"""Mockups for many subscriptions (BaudeInternal: the owner's "cope with a large amount of subs"): four directions
drawn with the app's own widgets (Settings → Subscriptions' Page bar, cards, usage_lines, boxed lists), each saved as
OUT/desk-<n>.png. Not a feature: a render rig. Run: WT=<worktree> OUT=<dir> python3 mockups/subs_ideas.py [n]."""
import os
import sys
import time

WT, OUT = os.environ["WT"], os.environ["OUT"]
sys.path.insert(0, WT + "/tests")
sys.path.insert(0, WT)
os.chdir(WT)
import test_baude as T  # noqa: E402  (its environment, and the app's CSS)
from gi.repository import Adw, Gtk  # noqa: E402
import subscriptionpage as S  # noqa: E402

NOW = time.time()
H, M = 3600, 60

# (provider, name, host, five-hour %, week %, five-hour resets in, week resets in)
SUBS = [
    ("claude", "Work", "workshop", 92, 71, 40 * M, 2 * 24 * H),
    ("claude", "Home", "workshop", 12, 38, 3 * H, 9 * H),
    ("claude", "Team A", "lab", 100, 64, 72 * M, 3 * 24 * H),
    ("claude", "Team B", "lab", 45, 88, 2 * H, 26 * H),
    ("claude", "Spare", "studio", 3, 9, 4 * H, 5 * 24 * H),
    ("claude", "Night", "studio", 0, 22, 5 * H, 6 * H),
    ("codex", "Personal", "workshop", 30, 40, 4 * H, 4 * 24 * H),
    ("codex", "Pro", "lab", 100, 100, 3 * H, 3 * 24 * H),
    ("antigravity", "Ultra", "studio", 20, 35, 5 * H, 6 * 24 * H),
    ("antigravity", "CLI default", "lab", 55, 60, 2 * H, 2 * 24 * H),
]
TITLE = {"claude": "Claude", "codex": "Codex", "antigravity": "Antigravity"}


def ago(s):
    """How long till s seconds from now, as a person says it."""
    if s < H:
        return f"{int(s // M)} min"
    if s < 24 * H:
        h, m = divmod(int(s // M), 60)
        return f"{h} h {m} min" if m and h < 3 else f"{h} h"
    d = int(s // (24 * H))
    return "1 day" if d == 1 else f"{d} days"


def label(text, *classes, **kw):
    return Gtk.Label(label=text, xalign=0, css_classes=list(classes), **kw)


def mini_bar(name, pct, width=110):
    """A limit as a compact row's: its name and percentage over a short bar."""
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3, valign=Gtk.Align.CENTER, width_request=width,
                  hexpand=False)
    line = Gtk.Box(spacing=6)
    line.append(label(name, "caption", hexpand=True))
    line.append(label(f"{pct}%", "caption", "dim-label", "numeric"))
    box.append(line)
    box.append(Gtk.ProgressBar(fraction=pct / 100))
    return box


def more():
    return Gtk.MenuButton(icon_name="view-more-symbolic", valign=Gtk.Align.CENTER, css_classes=["flat"])


def pill(text, accent=False):
    p = label(text, "caption", valign=Gtk.Align.CENTER)
    p.add_css_class("accent" if accent else "dim-label")
    return p


def top_bar(group, left=None):
    """Settings → Subscriptions' own bar (Page's): By Host | By Provider (or left), Add Subscription, All hosts."""
    bar = Gtk.Box(spacing=8)
    if left is None:
        views = Gtk.Box(css_classes=["linked"], valign=Gtk.Align.CENTER)
        a = Gtk.ToggleButton(label="By Host", active=True)
        views.append(a)
        views.append(Gtk.ToggleButton(label="By Provider", group=a))
        left = views
    bar.append(left)
    bar.append(Gtk.Box(hexpand=True))
    bar.append(Gtk.Button(label="Add Subscription…", css_classes=["suggested-action"], valign=Gtk.Align.CENTER))
    bar.append(Gtk.MenuButton(label="All hosts", valign=Gtk.Align.CENTER))
    group.add(bar)


def linked(*names, on=0):
    box = Gtk.Box(css_classes=["linked"], valign=Gtk.Align.CENTER)
    first = None
    for i, n in enumerate(names):
        b = Gtk.ToggleButton(label=n, active=i == on, group=first)
        first = first or b
        box.append(b)
    return box


def boxed(rows):
    lb = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE, css_classes=["boxed-list"])
    for r in rows:
        lb.append(r)
    return lb


def compact_row(p, name, host, five, week, r5, rw, extra=None, with_provider=True):
    row = Adw.ActionRow(title=name, subtitle=f"{host} · {TITLE[p]}" if with_provider else host)
    if extra is not None:
        row.add_suffix(extra)
    row.add_suffix(mini_bar("5 h", five))
    row.add_suffix(mini_bar("Week", week))
    row.add_suffix(label(f"resets in {ago(r5 if five >= 100 else min(r5, rw))}", "caption", "dim-label",
                         width_chars=14, valign=Gtk.Align.CENTER))
    row.add_suffix(more())
    return row


def stat(n, what):
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, hexpand=True)
    box.append(label(n, "title-2", "numeric"))
    box.append(label(what, "dim-label"))
    return box


def strip(*stats):
    card = Gtk.Box(css_classes=["card"], spacing=12)
    inside = Gtk.Box(spacing=24, hexpand=True, margin_top=12, margin_bottom=12, margin_start=16, margin_end=16)
    for s in stats:
        inside.append(stat(*s))
    card.append(inside)
    return card


def caption(page, title, line):
    """The direction's name and what it is, above the page (the mockup's, not the app's)."""
    g = Adw.PreferencesGroup()
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, margin_bottom=6)
    box.append(label(title, "title-1"))
    box.append(label(line, "dim-label", wrap=True))
    g.add(box)
    page.add(g)


LOCAL = "workshop"  # (this machine's host: its subscriptions' names said bare, the others' with their host)
# (Antigravity's four limits: its Gemini models' and the Claude models it runs, each a five-hour and a week)
AG = {"Ultra": [("Neon 5h", 20, 5 * H), ("Neon Week", 35, 6 * 24 * H), ("Claude 5h", 64, 2 * H), ("Claude Week", 41, 6 * 24 * H)],
      "CLI default": [("Neon 5h", 55, 2 * H), ("Neon Week", 60, 2 * 24 * H), ("Claude 5h", 100, 50 * M), ("Claude Week", 73, 2 * 24 * H)]}


def logo(p):
    return Gtk.Image.new_from_file(os.path.join(S.icons.folder("models"), "baude-model-%s-symbolic.svg" % dict(
        (a, c) for a, _b, c in S.PROVIDERS)[p]))


import chatparts  # noqa: E402
from gi.repository import Graphene, Pango  # noqa: E402


class UsageMeter(chatparts.ContextMeter):
    """The context bar as a limit's: its percentage at its left (on the fill, mostly), as wide as it's given."""

    def width_of(self, least, natural):
        return least, natural

    def do_snapshot(self, snapshot):
        Gtk.LevelBar.do_snapshot(self, snapshot)
        width, height = self.get_width(), self.get_height()
        layout = self.create_pango_layout(self.text)
        attrs = Pango.AttrList()
        attrs.insert(Pango.attr_scale_new(0.8))
        attrs.insert(Pango.attr_font_features_new("tnum"))
        layout.set_attributes(attrs)
        text_w, text_h = (v / Pango.SCALE for v in layout.get_size())
        origin = Graphene.Point().init(5, (height - text_h) / 2)
        fill = int(width * self.get_value())
        found, bg = self.get_style_context().lookup_color("window_bg_color")
        for start, end, on_fill in ((0, fill, True), (fill, width, False)):
            if end <= start:
                continue
            snapshot.push_clip(Graphene.Rect().init(start, 0, end - start, height))
            snapshot.save()
            snapshot.translate(origin)
            snapshot.append_layout(layout, bg if on_fill and found else self.get_color())
            snapshot.restore()
            snapshot.pop()


def limit_bar(name, pct, reset, width=230):
    """A limit as a ledger row's: its name, when it resets at the right; the context bar under them, its percentage
    in it at the left (amber past 60%, red past 85%, as the context's)."""
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, valign=Gtk.Align.CENTER, width_request=width,
                  hexpand=False)
    line = Gtk.Box(spacing=6)
    line.append(label(name, "caption", hexpand=True))
    line.append(label(f"resets in {ago(reset)}", "caption", "dim-label"))
    box.append(line)
    bar = UsageMeter(min_value=0, max_value=1, value=min(1, pct / 100), hexpand=True)
    for n in ("low", "high", "full"):
        bar.remove_offset_value(n)
    bar.add_offset_value("ctx-low", 0.6)
    bar.add_offset_value("ctx-mid", 0.85)
    bar.add_offset_value("ctx-high", 1.0)
    bar.set_text(f"{pct}%")
    box.append(bar)
    return box


def ledger_row(p, name, host, five, week, r5, rw):
    """A ledger row: the provider's logo, the name and (not this machine's) its host's tag at its top left; its limits
    at the right, 5h and Week on a line (Antigravity's under a heading for each model family: Neon, Claude)."""
    import widgets
    row = Adw.ActionRow()
    who = Gtk.Box(spacing=8, valign=Gtk.Align.START, margin_top=12)
    who.append(logo(p))
    who.append(label(name))
    if host != LOCAL:
        who.append(widgets.host_tag(host, apart=True))
    row.add_prefix(who)
    groups = [(f, [(n.split()[1], pct, r) for n, pct, r in AG[name] if n.startswith(f)]) for f in ("Neon", "Claude")] \
        if name in AG else [(None, [("5h", five, r5), ("Week", week, rw)])]
    bars = Gtk.Grid(column_spacing=20, row_spacing=8, margin_top=10, margin_bottom=10, valign=Gtk.Align.CENTER)
    y = 0
    for family, limits in groups:
        if family:
            bars.attach(label(family, "caption-heading"), 0, y, 2, 1)
            y += 1
        for i, (n, pct, r) in enumerate(limits):
            bars.attach(limit_bar(n, pct, r), i, y, 1, 1)
        y += 1
    row.add_suffix(bars)
    m = more()
    m.set_valign(Gtk.Align.START)
    m.set_margin_top(6)
    row.add_suffix(m)
    return row


def exhausted(s):
    return s[3] >= 100 or s[4] >= 100 or any(pct >= 100 for _n, pct, _r in AG.get(s[1], ()))


def ledger(page):
    caption(page, "A · Ledger",
            "Every host's subscriptions as one compact list, a row each, sorted by what's left; exhausted ones apart.")
    g = Adw.PreferencesGroup()
    top_bar(g)
    page.add(g)
    g = Adw.PreferencesGroup()
    bar = Gtk.Box(spacing=8)
    bar.append(label("Sort", "dim-label", valign=Gtk.Align.CENTER))
    bar.append(linked("Most Left", "Resets Soonest", "Host", "Name"))
    g.add(bar)
    page.add(g)
    g = Adw.PreferencesGroup()
    g.add(boxed([ledger_row(*s) for s in sorted([s for s in SUBS if not exhausted(s)], key=lambda s: s[3] + s[4])]))
    page.add(g)
    g = Adw.PreferencesGroup(title="Exhausted")
    g.add(boxed([ledger_row(*s) for s in SUBS if exhausted(s)]))
    page.add(g)


def pools(page):
    caption(page, "B · Pools",
            "A chat runs on a pool, not one subscription. Baude puts each new chat on the member with the most room "
            "and moves a chat on when its subscription runs out, instead of stopping it.")
    g = Adw.PreferencesGroup()
    top_bar(g, linked("Pools", "By Host", "By Provider"))
    page.add(g)
    for p, members, next_ in (("claude", [s for s in SUBS if s[0] == "claude"], "Spare"),
                              ("codex", [s for s in SUBS if s[0] == "codex"], "Personal")):
        g = Adw.PreferencesGroup()
        card = Gtk.Box(css_classes=["card"])
        inside = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10, hexpand=True, margin_top=10,
                         margin_bottom=12, margin_start=12, margin_end=6)
        top = Gtk.Box(spacing=8)
        top.append(S.provider_heading(S.title_of(p), dict((a, c) for a, _b, c in S.PROVIDERS)[p]))
        hosts = len({s[2] for s in members})
        top.append(label(f"{len(members)} subscriptions on {hosts} hosts", "dim-label", valign=Gtk.Align.CENTER))
        top.append(more())
        inside.append(top)
        bars = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6, margin_end=6)
        live = [s for s in members if s[3] < 100]
        five = round(sum(s[3] for s in members) / len(members))
        week = round(sum(s[4] for s in members) / len(members))
        S.usage_lines(bars, [("five_hour", "Five Hour", five, None), ("seven_day", "Weekly", week, None)])
        for child, text in zip(list(S._children(bars))[0::2], ("The Pool's Five Hours", "The Pool's Week")):
            child.get_first_child().set_label(text)
        inside.append(bars)
        nxt = Gtk.Box(spacing=8)
        nxt.append(label("New chats go to", "dim-label"))
        nxt.append(label(f"{next_} on {next(s[2] for s in members if s[1] == next_)}", "heading"))
        nxt.append(label(f"· the most room of {len(live)} with any left", "dim-label"))
        inside.append(nxt)
        card.append(inside)
        g.add(card)
        rows = []
        for s in sorted(members, key=lambda s: s[3] + s[4]):
            extra = pill("Next", True) if s[1] == next_ else pill("Resting") if s[3] >= 100 else None
            rows.append(compact_row(*s, extra=extra, with_provider=False))
        g.add(Gtk.Box(height_request=6))
        g.add(boxed(rows))
        page.add(g)
    g = Adw.PreferencesGroup(title="How the Pool Picks")
    for t, sub, on in (("Most Room First", "a new chat takes the member with the most of its limits left", True),
                       ("Move Chats When One Runs Out", "the chat goes on with the next member, its history kept", True),
                       ("Keep a Chat Where It Started", "only new chats are spread; a running chat isn't moved", False)):
        g.add(Adw.SwitchRow(title=t, subtitle=sub, active=on))
    page.add(g)


def reset_aware(page):
    caption(page, "C · Use It Before It Resets",
            "Limits left unused at a reset are lost. Baude forecasts each subscription to its reset and sends new chats "
            "to the ones that would otherwise waste the most; the ones on pace to run out early wait.")
    g = Adw.PreferencesGroup()
    top_bar(g)
    page.add(g)
    g = Adw.PreferencesGroup()
    g.add(strip(("31%", "of this week's limits would go unused"), ("Home", "resets in 9 h with 62% left"),
                ("Team B", "on pace to run out tomorrow")))
    page.add(g)
    g = Adw.PreferencesGroup()
    g.add(boxed([Adw.SwitchRow(title="Send New Chats Where They'd Be Wasted",
                               subtitle="the subscription that would leave the most unused at its reset first", active=True)]))
    page.add(g)
    rows = []
    forecast = [("Home", "workshop", 38, 9 * H, "62% unused at reset", "Use first", True),
                ("Night", "studio", 22, 6 * H, "78% unused at reset", "Use first", True),
                ("Spare", "studio", 9, 5 * 24 * H, "on pace: 40% unused", None, False),
                ("Work", "workshop", 71, 2 * 24 * H, "on pace", None, False),
                ("Team A", "lab", 64, 3 * 24 * H, "resting 1 h 12 min", "Resting", False),
                ("Team B", "lab", 88, 26 * H, "runs out tomorrow 10:00", "Saving", False)]
    for name, host, week, reset, said, tag, accent in forecast:
        row = Adw.ActionRow(title=name, subtitle=f"{host} · Claude")
        if tag:
            row.add_suffix(pill(tag, accent))
        track = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3, valign=Gtk.Align.CENTER, width_request=280,
                        hexpand=False)
        line = Gtk.Box(spacing=6)
        line.append(label(f"Week {week}% · resets in {ago(reset)}", "caption", hexpand=True))
        line.append(label(said, "caption", "dim-label"))
        track.append(line)
        lvl = Gtk.LevelBar(min_value=0, max_value=100, value=week, mode=Gtk.LevelBarMode.CONTINUOUS)
        lvl.remove_offset_value("low")
        lvl.remove_offset_value("high")
        lvl.remove_offset_value("full")
        track.append(lvl)
        row.add_suffix(track)
        row.add_suffix(more())
        rows.append(row)
    g = Adw.PreferencesGroup(title="Claude, Till Each Weekly Reset")
    g.add(boxed(rows))
    page.add(g)


def lanes(page):
    caption(page, "D · Lanes",
            "Subscriptions in lanes: flat-rate ones used first, the next lane only when the first is out, "
            "billed API keys last with a daily cap; and who may use which lane.")
    g = Adw.PreferencesGroup()
    top_bar(g, linked("Lanes", "By Host", "By Provider"))
    page.add(g)
    for title, desc, subs in (
            ("Use First", "flat-rate subscriptions, the one with most left taken",
             [s for s in SUBS if s[1] in ("Spare", "Night", "Home", "Personal")]),
            ("Then", "once every subscription in Use First is out",
             [s for s in SUBS if s[1] in ("Work", "Team A", "Team B")])):
        g = Adw.PreferencesGroup(title=title, description=desc)
        g.add(boxed([compact_row(*s) for s in subs]))
        page.add(g)
    g = Adw.PreferencesGroup(title="Billed, Last Resort", description="API keys: only when both lanes are out")
    row = Adw.ActionRow(title="Team API key", subtitle="lab · Claude · billed per token")
    spend = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=3, valign=Gtk.Align.CENTER, width_request=236,
                        hexpand=False)
    line = Gtk.Box(spacing=6)
    line.append(label("Today", "caption", hexpand=True))
    line.append(label("$4.20 of $10.00 cap", "caption", "dim-label", "numeric"))
    spend.append(line)
    spend.append(Gtk.ProgressBar(fraction=0.42))
    row.add_suffix(spend)
    row.add_suffix(more())
    g.add(boxed([row]))
    page.add(g)
    g = Adw.PreferencesGroup(title="Who Uses Which")
    for t, picked in (("My Chats", 0), ("Bots and Their Tasks", 1), ("Subagents", 1)):
        m = Gtk.StringList()
        for s in ("Use First, then the rest", "Then only", "Billed too"):
            m.append(s)
        g.add(Adw.ComboRow(title=t, model=m, selected=picked))
    page.add(g)


APP = None


def shot(n, build):
    global APP
    APP = APP or T.App()
    app = APP
    win = Adw.ApplicationWindow(application=app.app, default_width=980, default_height=1400)
    page = Adw.PreferencesPage()
    from widgets import walk
    for clamp in walk(page):
        if isinstance(clamp, Adw.Clamp):
            clamp.set_maximum_size(100_000)
            clamp.set_tightening_threshold(100_000)
    build(page)
    tv = Adw.ToolbarView()
    tv.add_top_bar(Adw.HeaderBar(title_widget=Adw.WindowTitle(title="Subscriptions")))
    tv.set_content(page)
    win.set_content(tv)
    win.present()
    T.pump(1.0)
    h = tv.measure(Gtk.Orientation.VERTICAL, 980)[1]
    inner = page.get_first_child()
    want = 0
    for w in walk(page):
        if isinstance(w, Adw.Clamp):
            want = max(want, w.measure(Gtk.Orientation.VERTICAL, 980)[1])
    hh = max(h, want + 120)
    win.set_default_size(980, hh)
    win.set_size_request(980, hh)
    T.pump(1.0)
    snap = Gtk.Snapshot()
    Gtk.WidgetPaintable(widget=win).snapshot(snap, win.get_width(), win.get_height())
    win.get_native().get_renderer().render_texture(snap.to_node(), None).save_to_png(f"{OUT}/desk-{n}.png")
    print("shot", n, win.get_width(), win.get_height(), flush=True)
    win.close()


if __name__ == "__main__":
    which = sys.argv[1:] or ["a", "b", "c", "d"]
    for n, build in (("a", ledger), ("b", pools), ("c", reset_aware), ("d", lanes)):
        if n in which:
            shot(n, build)
    os._exit(0)
