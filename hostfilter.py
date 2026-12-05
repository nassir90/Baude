"""hostfilter — the Hosts filter (BaudeInternal#318, #383, #544, #565): a menu listing each host reached now (or, as
the Inbox's Bots filter has it, what items gives), picked as the Git page's branches are: a click picks one alone and
closes the menu; Shift or Ctrl (⌘) and a click adds it or takes it out, the menu left open; the ones picked lit, as a
list's selection is (no checks); none picked is all of them (no All row). Drawn as the model picker is: a search over
them, each with its icon (a Bot's picture) at its left, the ones picked first, a rule, then the rest. The pick is kept
by its page (settings.json's <key>); with nothing kept, the host picked beside New session, or all (every).
Subscriptions, Dependencies, Access and the Inbox use it."""
import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Gdk, GLib, Gtk  # noqa: E402

from baudelib import wording  # noqa: E402


def hosts_here(win):
    """The hosts there are to pick, as [(key, where, name)]: this machine's first, then each other one reached now."""
    from sessionlist import THIS_MACHINE, network, remote_name
    out = [("local", {"via": "local"}, THIS_MACHINE)]
    try:
        remotes = network().remotes()
    except Exception:  # noqa: BLE001 (no network yet: this machine's only)
        remotes = []
    for r in remotes:
        if r.state == "alive" and not r.mine and not r.phone:
            out.append((r.key, r.where, remote_name(r)))
    return out


def host_face(key, _where, _name):
    """A host's icon at its left in the menu: this machine's, or another's."""
    return Gtk.Image.new_from_icon_name("computer-symbolic" if key == "local" else "network-server-symbolic")


class Item(Gtk.ListBoxRow):
    """A thing to pick in the menu: its face and name; active while it's picked (its row lit)."""

    def __init__(self, menu, key, name, face):
        super().__init__()
        self.menu, self.key, self.name = menu, key, name
        box = Gtk.Box(spacing=8, margin_top=4, margin_bottom=4, margin_start=4, margin_end=8)
        if face is not None:
            box.append(face)
        box.append(Gtk.Label(label=name, xalign=0, hexpand=True))
        self.count = Gtk.Label(xalign=1, css_classes=["dim-label", "numeric"], visible=False)  # (counts: how many)
        box.append(self.count)
        self.set_child(box)

    def get_active(self):
        return self.is_selected()

    def set_active(self, on):
        if on != self.is_selected():
            (self.menu.list.select_row if on else self.menu.list.unselect_row)(self)


class HostsFilter(Gtk.MenuButton):
    """The Hosts menu (key: its pick's setting): changed(), each time the hosts picked change. shown(): the hosts to
    show, [(key, where, name)]."""

    MULTI = Gdk.ModifierType.SHIFT_MASK | Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.META_MASK

    def __init__(self, win, key, changed, every=False, items=None, words=None, faces=None, adds=False, menu=None,
                 quiet=False, counts=None):
        """items(win): what's to pick, [(key, where, name)] (the hosts reached: hosts_here; the Inbox's Bots, say);
        words: {"tip", "all", "none", "search"}, as said of them (the hosts' by default); faces(key, where, name): the
        widget at an item's left (a host's icon by default). (adds: as every menu now picks, kept for its callers.)
        counts(win): {key: how many it has now}, each said at its row's right, the most first, and only those with
        any listed till something's searched for (BaudeInternal#569 A: Gmail's labels' counts)."""
        self.items = items or hosts_here
        self.counts, self.count_of = counts, {}
        self.faces = faces or host_face
        self.words = {"tip": wording.say("subscriptions.hosts"), "all": wording.say("subscriptions.all_hosts"),
                      "none": wording.say("subscriptions.no_hosts"), "search": wording.say("subscriptions.search_hosts"),
                      **(words or {})}
        super().__init__(valign=Gtk.Align.CENTER, tooltip_text=self.words["tip"])
        if quiet:  # (small, dim and flat beside a search, as the Inbox's and the sidebar's are)
            for c in ("flat", "dim-label", "caption"):
                self.add_css_class(c)
        self.win, self.key, self.changed, self.syncing = win, key, changed, False
        self.alone = False  # (a plain click just picked one alone: the menu closes as it's let go of)
        self.every_first = every  # (nothing kept yet: all, not the sidebar's host)
        self.box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, margin_top=6, margin_bottom=6,
                           margin_start=6, margin_end=6)
        self.search = Gtk.SearchEntry(placeholder_text=self.words["search"], margin_bottom=4)
        self.search.connect("search-changed", lambda *_: self.narrow())
        self.box.append(self.search)
        self.list = Gtk.ListBox(selection_mode=Gtk.SelectionMode.MULTIPLE, activate_on_single_click=False,
                                css_classes=["model-list"])
        self.list.set_header_func(self.rule_before)
        self.list.connect("selected-rows-changed", lambda *_: not self.syncing and self.selected())
        self.list.connect("row-activated", lambda *_: self.popdown())  # (Enter, a double click: done)
        click = Gtk.GestureClick(button=Gdk.BUTTON_PRIMARY, propagation_phase=Gtk.PropagationPhase.CAPTURE)
        click.connect("pressed", self.pressed)
        click.connect("released", lambda *_: GLib.idle_add(self.alone_done))
        self.list.add_controller(click)
        if menu is not None:  # (a right-click on one: its own menu, menu(key, row, x, y): a group's Rename, Delete)
            context = Gtk.GestureClick(button=Gdk.BUTTON_SECONDARY)
            context.connect("pressed", lambda _g, _n, x, y: (row := self.list.get_row_at_y(int(y))) is not None and
                            isinstance(row, Item) and menu(row.key, row, x, y - row.get_allocation().y))
            self.list.add_controller(context)
        self.box.append(self.list)
        self.checks, self.made, self.first = {}, None, set()
        self.set_popover(Gtk.Popover(child=self.box, css_classes=["model-palette"]))
        self.get_popover().connect("show", lambda *_: self.fill())  # (what's there to pick now: hosts come and go)
        self.fill()

    def fill(self):
        """A row for each thing there is to pick now (items), made again only when they've changed; then put in
        order (arrange)."""
        items = self.items(self.win)
        if self.made != [(k, n) for k, _w, n in items]:
            self.made = [(k, n) for k, _w, n in items]
            for row in self.checks.values():
                self.list.remove(row)
            self.checks = {}
            for k, where, name in items:
                row = Item(self, k, name, self.faces(k, where, name))
                self.list.append(row)
                self.checks[k] = row
        if self.counts is not None:
            self.count_of = self.counts(self.win)
            for k, row in self.checks.items():
                n = self.count_of.get(k, 0)
                row.count.set_label(str(n))
                row.count.set_visible(n > 0)
        self.sync()
        self.arrange()

    def arrange(self):
        """The ones picked first, a rule, then the rest (as the menu's opened: never as it's clicked in, so nothing
        moves under the pointer); the search emptied."""
        picked = self.picked()
        self.first = set() if picked == "all" else {k for k in picked if k in self.checks}
        order = {k: i for i, k in enumerate(sorted(self.checks, key=lambda k: -self.count_of.get(k, 0))
                                             if self.counts is not None else self.checks)}
        self.list.set_sort_func(lambda a, b: (a.key not in self.first) - (b.key not in self.first) or
                                order[a.key] - order[b.key])
        self.list.invalidate_sort()
        self.list.set_sort_func(None)
        self.list.invalidate_headers()
        self.search.set_text("")
        self.narrow()

    def rule_before(self, row, before):
        """The rule between the ones picked and the rest (none while searching)."""
        rule = before is not None and before.key in self.first and row.key not in self.first and \
            not self.search.get_text().strip()
        if rule != isinstance(row.get_header(), Gtk.Separator):
            row.set_header(Gtk.Separator(margin_top=4, margin_bottom=4) if rule else None)

    def narrow(self):
        """Only the ones whose names have what's searched for."""
        q = self.search.get_text().strip().lower()
        for row in self.checks.values():
            row.set_visible(q in row.name.lower() if q else self.counts is None or
                            self.count_of.get(row.key, 0) > 0 or row.key in self.first)
        self.list.invalidate_headers()

    def default_key(self):
        where, name = self.win.terminal_host()
        return next((k for k, w, n in self.items(self.win) if w == where or n == name), "local")

    def picked(self):
        from widgets import load_settings
        got = load_settings().get(self.key)
        if got == []:  # (none picked: all of them)
            return "all"
        return got if got == "all" or isinstance(got, list) else "all" if self.every_first else [self.default_key()]

    def shown(self):
        hosts, picked = self.items(self.win), self.picked()
        return hosts if picked == "all" else [h for h in hosts if h[0] in picked]

    def pick(self, keys):
        from widgets import save_settings
        save_settings(**{self.key: keys if keys else "all"})
        self.sync()
        self.changed()

    def pressed(self, gesture, _n, _x, y):
        """A click on a row: with Shift or Ctrl (⌘), it's added or taken out, the menu left open; else it alone is
        picked, the menu closing as it's let go of (clicked)."""
        row = self.list.get_row_at_y(int(y))
        if isinstance(row, Item):
            gesture.set_state(Gtk.EventSequenceState.CLAIMED)
            self.clicked(gesture, row.key)

    def clicked(self, gesture, key):
        if gesture.get_current_event_state() & self.MULTI:
            row = self.checks.get(key)
            if row is not None:
                row.set_active(not row.get_active())
            return
        self.alone = True
        self.pick([key])

    def alone_done(self):
        """After a plain click's let go of: the menu closed."""
        if self.alone:
            self.alone = False
            self.popdown()
        return False

    def selected(self):
        """The rows picked changed (a Shift or Ctrl click, the keys): kept; none, or every one, is all."""
        now = {r.key for r in self.list.get_selected_rows() if isinstance(r, Item)}
        self.pick("all" if not now or now >= set(self.checks) else [k for k in self.checks if k in now])

    def toggled(self, key, on):
        row = self.checks.get(key)
        if row is not None:
            row.set_active(on)

    def sync(self):
        picked, self.syncing = self.picked(), True
        try:
            for k, row in self.checks.items():
                row.set_active(picked != "all" and k in picked)
        finally:
            self.syncing = False
        names = {k: n for k, _w, n in self.items(self.win)}
        self.set_label(self.words["all"] if picked == "all" else
                       ", ".join(names.get(k, k) for k in picked) or self.words["all"])
