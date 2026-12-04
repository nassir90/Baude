"""hostfilter — Settings' Hosts filter (BaudeInternal#318, #383, #544): a menu with All hosts and a check for each
host reached now, the host picked beside New session till others are picked, the pick kept by its page (settings.json's
<key>). A click on a host picks it alone and closes the menu, as a list's selection does; Shift or Ctrl (⌘) and a
click adds it or takes it away, the menu left open; All hosts goes between all and none; every one ticked is All
hosts again. Subscriptions, Dependencies, Access and the Inbox's Running use it. Drawn as the model picker is
(BaudeInternal#565): a search over them, each with its icon (a Bot's picture) at its left, the ones picked first, a
rule, then the rest, as the Git page's branches are."""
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


class HostsFilter(Gtk.MenuButton):
    """The Hosts menu (key: its pick's setting): changed(), each time the hosts picked change. shown(): the hosts to
    show, [(key, where, name)]."""

    def __init__(self, win, key, changed, every=False, items=None, words=None, faces=None, adds=False):
        """items(win): what's to pick, [(key, where, name)] (the hosts reached: hosts_here; the Inbox's Bots, say);
        words: {"tip", "all", "none", "search"}, as said of them (the hosts' by default); faces(key, where, name): the
        widget at an item's left (a host's icon by default); adds: a plain click adds an item or takes it out, as
        Shift or Ctrl and a click does (the Inbox's, #565), not picks it alone."""
        self.items = items or hosts_here
        self.faces, self.adds = faces or host_face, adds
        self.words = {"tip": wording.say("subscriptions.hosts"), "all": wording.say("subscriptions.all_hosts"),
                      "none": wording.say("subscriptions.no_hosts"), "search": wording.say("subscriptions.search_hosts"),
                      **(words or {})}
        super().__init__(valign=Gtk.Align.CENTER, tooltip_text=self.words["tip"])
        self.win, self.key, self.changed, self.syncing = win, key, changed, False
        self.alone = False  # (a plain click just picked a host alone: the check's own toggle after it isn't a pick)
        self.every_first = every  # (nothing picked yet: All hosts, not the sidebar's host)
        self.box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, margin_top=6, margin_bottom=6,
                           margin_start=6, margin_end=6)
        self.search = Gtk.SearchEntry(placeholder_text=self.words["search"], margin_bottom=4)
        self.search.connect("search-changed", lambda *_: self.narrow())
        self.box.append(self.search)
        self.every = Gtk.CheckButton(label=self.words["all"], visible=not adds)  # (adds: none picked is all, no row
        # for it: the owner, #565)
        self.every.connect("toggled", lambda b: not self.syncing and self.pick("all" if b.get_active() else []))
        self.box.append(self.every)
        self.checks, self.made = {}, None
        self.rule = Gtk.Separator(margin_top=4, margin_bottom=4)  # (between the ones picked and the rest)
        self.box.append(self.rule)
        self.set_popover(Gtk.Popover(child=self.box, css_classes=["model-palette"]))
        self.get_popover().connect("show", lambda *_: self.fill())  # (what's there to pick now: hosts come and go)
        self.fill()

    def fill(self):
        """A check for each thing there is to pick now (items), made again only when they've changed."""
        items = self.items(self.win)
        if self.made == [(k, n) for k, _w, n in items]:
            return self.arrange()
        self.made = [(k, n) for k, _w, n in items]
        for check in self.checks.values():
            self.box.remove(check)
        self.checks = {}
        for k, where, name in items:
            check = Gtk.CheckButton()
            face = Gtk.Box(spacing=8)
            if (icon := self.faces(k, where, name)) is not None:
                face.append(icon)
            face.append(Gtk.Label(label=name, xalign=0))
            check.set_child(face)
            check.name = name
            check.connect("toggled", lambda b, k=k: not self.syncing and self.toggled(k, b.get_active()))
            alone = Gtk.GestureClick(button=1, propagation_phase=Gtk.PropagationPhase.CAPTURE)  # (a plain click: it
            alone.connect("pressed", lambda g, *_a, k=k: self.clicked(g, k))                    # alone, #544)
            alone.connect("released", lambda *_a: GLib.idle_add(self.alone_done))
            check.add_controller(alone)
            self.box.append(check)
            self.checks[k] = check
        self.sync()
        self.arrange()

    def arrange(self):
        """The ones picked first, the rule, then the rest (as the menu's opened: never as it's clicked in, so nothing
        moves under the pointer); the search emptied."""
        picked = self.picked()
        first = [c for k, c in self.checks.items() if picked != "all" and k in picked]
        rest = [c for k, c in self.checks.items() if c not in first]
        prev = self.every
        for w in first + [self.rule] + rest:
            self.box.reorder_child_after(w, prev)
            prev = w
        self.rule.set_visible(bool(first) and bool(rest))
        self.search.set_text("")
        self.narrow()

    def narrow(self):
        """Only the ones whose names have what's searched for (the rule, while nothing is)."""
        q = self.search.get_text().strip().lower()
        for check in self.checks.values():
            check.set_visible(not q or q in check.name.lower())
        self.every.set_visible(not q and not self.adds)
        if q:
            self.rule.set_visible(False)

    def default_key(self):
        where, name = self.win.terminal_host()
        return next((k for k, w, n in self.items(self.win) if w == where or n == name), "local")

    def picked(self):
        from widgets import load_settings
        got = load_settings().get(self.key)
        if self.adds and got == []:  # (none picked: all, as the menu has no row for none)
            return "all"
        return got if got == "all" or isinstance(got, list) else "all" if self.every_first else [self.default_key()]

    def shown(self):
        hosts, picked = self.items(self.win), self.picked()
        return hosts if picked == "all" else [h for h in hosts if h[0] in picked]

    def pick(self, keys):
        from widgets import save_settings
        save_settings(**{self.key: keys})
        self.sync()
        self.changed()

    MULTI = Gdk.ModifierType.SHIFT_MASK | Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.META_MASK

    def clicked(self, gesture, key):
        """A host clicked: without Shift or Ctrl (⌘), it alone is picked and the menu closes (the quick way to just
        this machine, BaudeInternal#544); with one, the check toggles as it would, the menu left open."""
        if self.adds or gesture.get_current_event_state() & self.MULTI:  # (added or taken out, the check's own way)
            return
        self.alone = True  # (the check toggles itself as the click's let go of all the same: undone, toggled)
        self.pick([key])

    def alone_done(self):
        """After a plain click's let go of: the checks as picked, the menu closed."""
        if self.alone:
            self.alone = False
            self.sync()
            self.popdown()
        return False

    def toggled(self, key, on):
        if self.alone:  # (a plain click's own toggle: it picked alone already)
            self.alone = False
            self.sync()
            self.popdown()
            return
        picked = self.picked()
        if self.adds:  # (none ticked is all: one ticked narrows it to that one, more add)
            now = set() if picked == "all" else set(picked)
            now = (now | {key}) if on else (now - {key})
            self.pick(sorted(now) if now else "all")
            return
        now = set(self.checks) if picked == "all" else set(picked)
        now = (now | {key}) if on else (now - {key})
        self.pick("all" if now >= set(self.checks) else sorted(now))

    def sync(self):
        picked, self.syncing = self.picked(), True
        try:
            self.every.set_active(picked == "all")
            for k, check in self.checks.items():
                check.set_active(k in picked if picked != "all" else not self.adds)
        finally:
            self.syncing = False
        names = {k: n for k, _w, n in self.items(self.win)}
        self.set_label(self.words["all"] if picked == "all" else
                       ", ".join(names.get(k, k) for k in picked) or self.words["none"])
