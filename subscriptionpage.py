"""Settings → Subscriptions (Baude's and Record's; the phone's SubscriptionsScreen the same): the Claude, Codex and Antigravity
subscription accounts kept on the hosts picked (the host picked beside New session by default), changed there through
each host's accounts op (hostaccounts): a ledger, a row per subscription (its provider's logo, name, its host's tag
where it isn't under its host's heading, Disabled where it is; its limits as context bars with when they reset,
subscriptionparts; ⋮: an account's Rename…, Sign In Again… or Replace Token…, Remove…, and every row's Disable or
Enable, Auto Disable on Exhaustion and Auto Resume on Reset), read every USAGE_S while the page is shown in the window in
front, grouped by host or provider (Group By), sorted by usage or time to reset (Sort By), the exhausted last; and Add
Subscription… (where the host lacks the provider's program, greyed: Settings → Dependencies says what it needs).
A Claude account is signed in to with claude auth login run on
the host with the account's own folder: the page to open shown as a link, and a box for the code it shows; or added
with a pasted token from claude setup-token or an Anthropic API key (the only way where the host has no claude), or an
existing signed-in folder there (_Source's Login | Token | Folder). A Codex account is signed in to with codex login run
on the host, as a card (CodexLogin): the browser's by default (its page's link; for another machine's host, the
address the browser ends on passed back to it), or the device code's (its page's link and the code to enter there),
as the host says them. Also the chat's Sign in card's token box for a chat under a
token account (replace_token)."""
import html
import os
import re
import threading
import time

from gi.repository import Adw, Gio, GLib, Gtk, Pango

from baudelib import deps, icons, tokens, wire, wording
from widgets import gone
from subscriptionparts import clock_24h, limit_label, limit_lines  # noqa: F401  (limit_label: the page's, as ever)

PROVIDERS = (("claude", "report.claude", "claude"), ("codex", "programs.codex", "openai"),
             ("antigravity", "programs.antigravity", "gemini"))
USAGE_S = 30  # (how often a shown page reads its subscriptions' usage again)
PENDING_S = 1  # (how soon to re-list while the host is still checking Antigravity's CLI default)
CODEX_CLI = "codex"  # (Codex's CLI's own sign-in's usage key, as its host says it: accounts.CODEX_CLI)
ANTIGRAVITY_CLI = "antigravity"
LEDGER_W = 460  # (a row's limits, two to a line: their width)
SORTS = {"usage": "subscriptions.sort_usage", "reset": "subscriptions.sort_reset"}  # (Sort By's: its most used limit, its first reset)
MENU_USAGE_W = tokens.px("subscriptions.menu-usage-width")  # (☰'s usage row's least width: MenuUsage.fit)
STALE_OPACITY = tokens.number("subscriptions.stale-opacity")  # (a card's usage as the host last read it, till the page's own read answers)


def title_of(provider):
    """A provider's copy key (PROVIDERS'): report.claude, programs.codex."""
    return next(title for p, title, _logo in PROVIDERS if p == provider)


def provider_heading(title, logo):
    """A provider's heading: its logo and name."""
    heading = Gtk.Box(spacing=8)
    heading.append(Gtk.Image.new_from_file(os.path.join(icons.folder("models"), f"baude-model-{logo}-symbolic.svg")))
    label = Gtk.Label(label=wording.say(title), hexpand=True, xalign=0)
    label.add_css_class("heading")
    heading.append(label)
    return heading


def resume_line(at):
    """When a chat's host resumes it after a usage limit (seconds since 1970), in the viewer's local time and clock:
    Resumes at 3:20 PM, or Resumes Friday at 3:20 PM where it isn't today."""
    when = GLib.DateTime.new_from_unix_local(int(at))
    time = when.format("%H:%M" if clock_24h() else "%-I:%M %p")
    if when.format("%Y-%m-%d") == GLib.DateTime.new_now_local().format("%Y-%m-%d"):
        return wording.say("limit_resume.line", time=time)
    return wording.say("limit_resume.line_day", day=when.format("%A"), time=time)


class Ask:
    """One accounts request to a host (where), on a connection of its own (through the mesh, if that's how it's
    reached): answered(reply) once its answer comes (an error's too, as {"error": …}); heard(line) for each line a
    sign-in writes, state(login) for each state a Codex sign-in says (ChatLogin), pages(reply) for each answer to a
    callback (on its own thread); send(msg) another accounts message on it (a sign-in's code, or callback). stop() lets go of the connection, which stops a sign-in there. On the main thread."""

    def __init__(self, where, msg, answered, heard=None, state=None, pages=None):
        self.ch, self.stopped, self.state, self.pages, self.outstanding = None, False, state, pages, set()
        threading.Thread(target=self._run, args=(where, {"op": "accounts", "req": 1, **msg}, answered, heard),
                         daemon=True, name="accounts").start()

    def _run(self, where, msg, answered, heard):
        from baudelib import hosts
        try:
            if where.get("via") == "local" and not hosts.start_here():  # (this machine's: started if need be)
                raise OSError(wording.say("host_status.none_started", log=hosts.log_path()))
            ch, _info = wire.reach(where, timeout=10)
        except (OSError, ValueError) as e:
            return self._end(answered, {"error": str(e) or wording.say("host_status.no_answer")})
        self.ch = ch
        if self.stopped:
            return ch.close()
        ch.sock.settimeout(wire.SILENT_S)
        ch.keep_alive()
        ch.send(msg)
        end = None
        for m in ch:
            if m.get("req") != 1:
                continue
            if m.get("op") == "accounts" and "line" in m and "accounts" not in m:
                if heard is not None and not self.stopped:
                    GLib.idle_add(heard, m["line"])
                continue
            if m.get("op") == "accounts" and m.get("what") == "callback":
                self.outstanding.discard(m.get("cb"))
                if self.pages is not None and not self.stopped:
                    self.pages(m)
                continue
            if m.get("op") == "accounts" and "login" in m and "accounts" not in m:
                if self.state is not None and not self.stopped:
                    GLib.idle_add(self.state, m["login"])
                continue
            end = m if m.get("op") == "accounts" else {"error": wire.said(m)}
            break
        self._end(answered, end or {"error": wording.say("host_status.connection_dropped")})
        try:  # (a callback's page can come after the end: read on while one is asked and unanswered)
            ch.sock.settimeout(15)
            while end and self.outstanding and not self.stopped:
                for m in ch:
                    if m.get("req") == 1 and m.get("what") == "callback":
                        self.outstanding.discard(m.get("cb"))
                        if self.pages is not None and not self.stopped:
                            self.pages(m)
                        break
                else:
                    break
        except OSError:
            pass
        ch.close()

    def _end(self, answered, reply):
        if not self.stopped:
            GLib.idle_add(answered, reply)

    def send(self, msg):
        if msg.get("cb") is not None:
            self.outstanding.add(msg["cb"])
        return self.ch is not None and not self.stopped and self.ch.send({"op": "accounts", "req": 1, **msg})

    def stop(self):
        self.stopped = True
        if self.ch is not None:
            self.ch.close()


def hosts_here(win):
    """The hosts Subscriptions can show, as [(key, where, name)]: this machine's first, then each other one reached now
    (the network's: its Remotes alive)."""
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


class Page(Adw.PreferencesPage):
    """Settings → Subscriptions (BaudeInternal#318, #371): a Hosts filter (a check for each host there is, and All
    hosts; the host picked beside New session till others are picked, the pick kept: settings.json's
    subscription_hosts) and By Host / By Provider (subscription_view): each host's subscriptions under its name, or
    each provider's under its, every host's cards there named with their host. Ticking a host changes what's shown
    under the filter, its menu left open."""

    def __init__(self, win):
        super().__init__(title=wording.say("subscriptions.title"), icon_name="system-users-symbolic")
        from widgets import walk
        for clamp in walk(self):  # (as widgets.settings_page: rows as wide as the dialog)
            if isinstance(clamp, Adw.Clamp):
                clamp.set_maximum_size(100_000)
                clamp.set_tightening_threshold(100_000)
        self.win, self.sections = win, []
        top = Adw.PreferencesGroup()
        self.by_host = Gtk.Button(label=wording.say("new_session.host"), valign=Gtk.Align.CENTER)
        self.by_provider = Gtk.Button(label=wording.say("meta_settings.provider"), valign=Gtk.Align.CENTER)
        views = Gtk.Box(css_classes=["linked"], valign=Gtk.Align.CENTER)
        views.append(self.by_host)
        views.append(self.by_provider)
        self.sorts = {key: Gtk.Button(valign=Gtk.Align.CENTER) for key in SORTS}
        sorts = Gtk.Box(css_classes=["linked"], valign=Gtk.Align.CENTER)
        for key, button in self.sorts.items():  # (each pressed: ascending, descending, then neither: by name)
            button.connect("clicked", lambda _b, key=key: self.set_sort(key))
            sorts.append(button)
        self.hosts_btn = Gtk.MenuButton(valign=Gtk.Align.CENTER, tooltip_text=wording.say("subscriptions.hosts"))
        bar = Adw.WrapBox(child_spacing=18, line_spacing=8)  # (no card round it: Group By, Sort By, then Add and the
        for said, choice in (("subscriptions.group_by", views), ("subscriptions.sort_by", sorts)):  # hosts' menu, #375;
            part = Gtk.Box(spacing=8)                     # wrapping onto another line where the window's narrow: never
            part.append(Gtk.Label(label=wording.say(said), css_classes=["dim-label"],  # past its edge)
                                  valign=Gtk.Align.CENTER))
            part.append(choice)
            bar.append(part)
        self.add_btn = Gtk.Button(label=wording.say("subscriptions.add_subscription"), valign=Gtk.Align.CENTER,
                                  css_classes=["suggested-action"])  # (one Add for every host and kind: #384)
        self.add_btn.connect("clicked", lambda _b: self.pick_kind())
        ends = Gtk.Box(spacing=8)
        ends.append(self.add_btn)
        ends.append(self.hosts_btn)
        bar.append(ends)
        top.add(bar)
        self.add(top)
        self.body_group = Adw.PreferencesGroup()
        self.body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=24)
        self.body_group.add(self.body)
        self.holder = Gtk.Box()  # (the shown hosts' sections, drawing nothing themselves: their rows go in body)
        self.body_group.add(self.holder)
        self.add(self.body_group)
        self.spare = Gtk.Box(visible=False)  # (a host's subscriptions to add to when it isn't shown: never seen)
        self.body_group.add(self.spare)
        self.spares, self.lists, self.laid, self.arranging = {}, [], None, None
        for button, view in ((self.by_host, "host"), (self.by_provider, "provider")):  # (the one on pressed again: off,
            button.connect("clicked", lambda _b, view=view: self.set_view(view))       # not grouped, #701's follow-up)
        self.sync_views()
        self.sync_sorts()
        self.make_menu()
        self.show_sections()

    def view(self):
        """How the rows are grouped (settings.json's subscription_view): "host", "provider", or "none" (one list)."""
        from widgets import load_settings
        got = load_settings().get("subscription_view")
        return got if got in ("provider", "none") else "host"

    def set_view(self, view):
        """Group By's Host or Provider pressed: grouped so; pressed again while it's on, not grouped at all."""
        from widgets import save_settings
        save_settings(subscription_view="none" if self.view() == view else view)
        self.sync_views()
        self.arrange()

    def sync_views(self):
        """Group By's buttons as the sorts' are: the one on shaded."""
        now = self.view()
        for button, view in ((self.by_host, "host"), (self.by_provider, "provider")):
            (button.add_css_class if view == now else button.remove_css_class)("sort-on")

    def sort(self):
        """How the rows are sorted (settings.json's subscription_sort): (SORTS' key, descending), else None: by name."""
        from widgets import load_settings
        got = load_settings().get("subscription_sort")
        return (got.lstrip("-"), got.startswith("-")) if isinstance(got, str) and got.lstrip("-") in SORTS else None

    def set_sort(self, key):
        """A sort pressed: ascending, descending if it was, then off (by name); another's, ascending."""
        from widgets import save_settings
        now = self.sort()
        nxt = key if now is None or now[0] != key else ("-" + key) if not now[1] else None
        save_settings(subscription_sort=nxt)
        self.sync_sorts()
        self.arrange()

    def sync_sorts(self):
        """Each sort's button as it's on: its name with ↑ or ↓, shaded; else its name."""
        now = self.sort()
        for key, button in self.sorts.items():
            name = wording.say(SORTS[key])
            on = now is not None and now[0] == key
            button.set_label(wording.say("subscriptions.sorted_down" if now[1] else "subscriptions.sorted_up", name=name)
                             if on else name)
            (button.add_css_class if on else button.remove_css_class)("sort-on")

    def default_key(self):
        """The host picked beside New session's key, as hosts_here has it (this machine's: local)."""
        where, name = self.win.terminal_host()
        return next((k for k, w, n in hosts_here(self.win) if w == where or n == name), "local")

    def picked(self):
        """The hosts picked, by key ("all": every one there is; [] none), the host picked beside New session till
        any are picked."""
        from widgets import load_settings
        got = load_settings().get("subscription_hosts")
        return got if got == "all" or isinstance(got, list) else [self.default_key()]

    def pick(self, keys):
        from widgets import save_settings
        save_settings(subscription_hosts=keys)
        self.sync_checks()
        self.show_sections()

    def make_menu(self):
        """The filter's menu, made once (ticking leaves it open): All hosts, then a check for each host."""
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, margin_top=6, margin_bottom=6,
                      margin_start=6, margin_end=6)
        self.every = Gtk.CheckButton(label=wording.say("subscriptions.all_hosts"))
        self.every.connect("toggled", lambda b: not self.syncing and self.pick(
            "all" if b.get_active() else []))  # (all, or, unticked, none: BaudeInternal#383)
        box.append(self.every)
        self.checks, self.syncing = {}, False
        for key, _where, name in hosts_here(self.win):
            check = Gtk.CheckButton(label=name)
            check.connect("toggled", lambda b, key=key: not self.syncing and self.toggled(key, b.get_active()))
            box.append(check)
            self.checks[key] = check
        self.hosts_btn.set_popover(Gtk.Popover(child=box))
        self.sync_checks()

    def toggled(self, key, on):
        """A host ticked or unticked: from All hosts, the others stay picked (All hosts unticked); every one ticked,
        All hosts again."""
        picked = self.picked()
        now = set(self.checks) if picked == "all" else set(picked)
        now = (now | {key}) if on else (now - {key})
        self.pick("all" if now >= set(self.checks) else sorted(now))

    def sync_checks(self):
        """The menu's checks, and the button's label, as what's picked is."""
        picked, self.syncing = self.picked(), True
        try:
            self.every.set_active(picked == "all")
            for key, check in self.checks.items():
                check.set_active(picked == "all" or key in picked)  # (never locked: one unticked from all, the rest)
        finally:
            self.syncing = False
        names = {k: n for k, _w, n in hosts_here(self.win)}
        self.hosts_btn.set_label(wording.say("subscriptions.all_hosts") if picked == "all" else
                                 ", ".join(names.get(k, k) for k in picked) or wording.say("subscriptions.no_hosts"))

    def show_sections(self):
        """A section for each host under the filter, its rows laid out by arrange."""
        hosts, picked = hosts_here(self.win), self.picked()
        shown = hosts if picked == "all" else [h for h in hosts if h[0] in picked]
        for section in self.sections:
            section.stop_timer()
            self.holder.remove(section)
        self.sections = []
        for _k, where, name in shown:
            section = HostSubscriptions(self.win, where, name, named=len(shown) > 1, changed=self.arrange_soon)
            self.sections.append(section)
            self.holder.append(section)
        self.arrange()

    def section_for(self, key):
        """The host's subscriptions to add to: its section shown, else one kept out of sight."""
        where, name = next((w, n) for k, w, n in hosts_here(self.win) if k == key)
        for section in self.sections:
            if section.where == where:
                return section
        if key not in self.spares:
            self.spares[key] = HostSubscriptions(self.win, where, name)
            self.spare.append(self.spares[key])
        return self.spares[key]

    def arrange_soon(self):
        if self.arranging is None:
            self.arranging = GLib.idle_add(self.arrange)

    def groups(self):
        """The rows as they're laid out: [(heading: (host name) or (provider, title, logo), or None, [row])]; each
        host's (By Host) or provider's (By Provider), the hosts' in their order, a host's error first; the exhausted
        ones last, under Exhausted (None: its own heading), each list sorted as picked."""
        entries = [e for section in self.sections for e in section.entries]
        sort = self.sort()

        def order(e):
            if sort is None:
                return (e.name.casefold(), e.host)
            value = e.weekly_used() if sort[0] == "usage" else e.next_reset()
            if value is None or (sort[0] == "usage" and e.unread()):  # (unread, or no reset said: last either way)
                return (1, 0, e.name.casefold(), e.host)
            return (0, -value if sort[1] else value, e.name.casefold(), e.host)
        live = [e for e in entries if not e.exhausted()]
        out = []
        if self.view() == "none":  # (not grouped: one list, every host's, a host's error first)
            out += [(("error", s.host), [e.row for e in s.entries]) for s in self.sections if s.error_row]
            mine = sorted(live, key=order)
            if mine:
                out.append((("all",), [e.row for e in mine]))
        elif self.view() == "provider":
            out += [(("error", s.host), [e.row for e in s.entries]) for s in self.sections if s.error_row]
            for provider, title, logo in PROVIDERS:
                mine = sorted((e for e in live if e.provider == provider), key=order)
                if mine:
                    out.append(((provider, title, logo), [e.row for e in mine]))
        else:
            for section in self.sections:
                mine = sorted((e for e in live if e.section is section), key=order)
                if mine:
                    out.append((("host", section.host), [e.row for e in mine]))
        spent = sorted((e for e in entries if e.exhausted() and not e.error), key=order)
        if spent:
            out.append((None, [e.row for e in spent]))
        return out

    def arrange(self):
        """The rows laid out again (groups) where that's changed: each group's heading over its boxed list; a row's host
        tag shown where its heading isn't its host's (more than one host shown; never this machine's)."""
        self.arranging = None
        if gone(self):  # (its Settings closed meanwhile)
            return False
        groups = self.groups()
        laid = [(h, [id(r) for r in rows]) for h, rows in groups]
        if laid == self.laid:
            return False
        self.laid = laid
        for rows in self.lists:
            while (row := rows.get_first_child()) is not None:
                rows.remove(row)
        self.lists = []
        while (child := self.body.get_first_child()) is not None:
            self.body.remove(child)
        many = len(self.sections) > 1
        for heading, rows in groups:
            box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
            if heading is None:
                box.append(Gtk.Label(label=wording.say("subscriptions.exhausted"), xalign=0, css_classes=["heading"]))
            elif heading[0] == "all":
                pass  # (not grouped: no heading)
            elif heading[0] in ("host", "error"):
                if many:
                    box.append(Gtk.Label(label=heading[1], xalign=0, css_classes=["title-4"]))
            else:
                box.append(provider_heading(heading[1], heading[2]))
            listed = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE, css_classes=["boxed-list"])
            for row in rows:
                if getattr(row, "tag", None) is not None:
                    row.tag.set_visible(many and not row.here and (heading is None or heading[0] != "host"))
                listed.append(row)
            box.append(listed)
            self.lists.append(listed)
            self.body.append(box)
        return False

    def pick_kind(self):
        """Add Subscription… (BaudeInternal#384): the host (the first one shown, else the one picked beside New
        session) and which kind, each by its logo and name (one whose program isn't on that host greyed, said so),
        then that kind's own Add on that host; every section of that host read again after."""
        adders = {"claude": add_claude, "codex": add_codex, "antigravity": add_antigravity}
        hosts = hosts_here(self.win)
        picked = self.picked()
        first = next((k for k, _w, _n in hosts if picked == "all" or k in picked), self.default_key())
        keys = [k for k, _w, _n in hosts]
        rows = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE, css_classes=["boxed-list"])
        host_row = Adw.ComboRow(title=wording.say("new_session.host"),
                                model=Gtk.StringList.new([n for _k, _w, n in hosts]))
        host_row.set_selected(keys.index(first) if first in keys else 0)
        rows.append(host_row)
        dlg = Adw.AlertDialog(heading=wording.say("subscriptions.add_heading"), extra_child=rows,
                              close_response="cancel", default_response="cancel")
        dlg.add_response("cancel", wording.say("common.cancel"))
        kinds = []
        for provider, title, logo in PROVIDERS:
            row = Adw.ActionRow(title=wording.say(title))
            row.add_prefix(Gtk.Image.new_from_file(os.path.join(icons.folder("models"),
                                                                f"baude-model-{logo}-symbolic.svg")))
            row.next = Gtk.Image.new_from_icon_name("go-next-symbolic")
            row.add_suffix(row.next)
            row.provider = provider
            rows.append(row)
            kinds.append(row)
        dlg.section = None

        def grey(*_):
            section = dlg.section = self.section_for(keys[host_row.get_selected()])
            for row in kinds:
                missing = section.missing.get(row.provider) is not None
                row.set_activatable(not missing)
                row.set_sensitive(not missing)
                row.next.set_visible(not missing)
                row.set_subtitle(GLib.markup_escape_text(wording.say("subscriptions.not_installed", host=section.host))
                                 if missing else "")
            return section

        def chose(row):
            if getattr(row, "provider", None) is None or not row.get_activatable():
                return
            dlg.close()
            section = dlg.section
            added = adders[row.provider](section)
            if added is not None:
                added.connect("closed", lambda *_: self.reread(section.where))
        host_row.connect("notify::selected", lambda *_: grey().ask({"what": "list"}, lambda _r: grey()))
        grey()
        rows.connect("row-activated", lambda _l, row: chose(row))
        dlg.present(self.get_root())
        return dlg

    def reread(self, where):
        """The host's section read again: one was added to."""
        for section in self.sections:
            if section.where == where:
                section.ask({"what": "list"})


_KEPT = {}  # (each host's subscriptions as last read here, by where: a section made again (a view switched, a host
# picked) draws them at once and reads them again after, never starting empty: BaudeInternal#380)
KEPT_FIELDS = ("accounts", "claude_cli", "antigravity_cli", "missing", "disabled", "auto", "resumes", "codex_usage",
               "usage", "last", "tracked", "as_of", "ag_pending")


def _kept_key(where):
    import json as _json
    return _json.dumps(where, sort_keys=True, default=str)


class HostSubscriptions(Gtk.Box):
    """A host's subscriptions on the page (where, name), drawing nothing itself: its accounts as the host last said
    them, a ledger row each (entries: the Page lays them out), and each subscription's usage (usage: its usage key, an
    account's id, "" for Claude's CLI's own sign-in and CODEX_CLI for Codex's → its limits [(key, name, percent,
    resets)], or what to say instead), read as the page is shown and every USAGE_S while it is; till its first read
    answers, what the host last read (last: id → its limits), greyed. changed(): its rows, or what they're sorted by,
    changed."""

    def __init__(self, win, where, host, named=False, changed=None):
        super().__init__()
        self.where, self.host, self.named, self.changed = where, host, named, changed or (lambda: None)
        self.here = wire.is_local(self.where)  # (the host's this machine's: a sign-in's page opened here at once)
        self.accounts, self.claude_cli, self.antigravity_cli, self.missing = [], True, False, {}
        self.ag_pending, self.pending_timer = False, None
        self.disabled, self.auto = set(), set()  # (subscriptions disabled, and auto-disabling as they're exhausted: usage keys)
        self.resumes = set()  # (those resuming their chats a usage limit stopped as it resets: usage keys)
        self.codex_usage = False  # (whether the host reads Codex usage: an older host's reads of Codex's CLI default are Claude's)
        self.usage, self.bars, self.reading, self.last = {}, {}, set(), {}
        self.entries, self.error_row = [], None
        self.tracked = {}
        self.as_of = {}  # (a subscription's usage as its chats' turns last said it: when, by usage key)
        self.shown, self.timer, self.window_watch = None, None, None
        for field, value in (_KEPT.get(_kept_key(self.where)) or {}).items():  # (what's known of it already, #380)
            setattr(self, field, value)
        self.fill()
        self.ask({"what": "list"})
        self.listed_at = time.monotonic()
        self.connect("map", self.shown_now)
        self.connect("unmap", self.hidden)

    def ask(self, msg, then=None):
        """msg to the host; the page filled again from what it answers, then(reply) after, and its error said."""
        def answered(reply):
            if gone(self):  # (its Settings closed meanwhile: nothing of it to fill)
                return False
            if "accounts" in reply:
                self.took(reply)
            elif msg.get("what") == "list":
                self.fill(reply.get("error"))
            if then is not None:
                then(reply)
            elif reply.get("error") and msg.get("what") != "list":
                self.toast(reply["error"])
            return False
        return Ask(self.where, msg, answered)

    def took(self, reply):
        """An answer's accounts, whether the host has claude and what it lacks, kept and shown (drawn again
        only if they changed), and the usage the host last read, shown greyed where this page hasn't read it yet; a
        subscription not read yet, read."""
        self.accounts = reply["accounts"]
        last = {p: _limits(r["usage"]) for p, r in (reply.get("last_usage") or {}).items()}
        if last != self.last:
            self.last = last
            for profile in self.bars:
                if profile not in self.usage:
                    self.fill_bars(profile)
        self.claude_cli = reply.get("claude_cli", self.claude_cli)
        self.antigravity_cli = bool(reply.get("antigravity_cli"))
        self.ag_pending = bool(reply.get("antigravity_cli_pending"))
        self.missing = reply.get("missing") or {}
        self.codex_usage = bool(reply.get("codex_usage"))
        self.tracked = reply.get("antigravity_usage") or {}
        self.disabled, self.auto = set(reply.get("disabled") or ()), set(reply.get("auto_disable") or ())
        self.resumes = set(reply.get("auto_resume") or ())
        if self.drawn() != self.shown:
            self.fill()
        self.keep()
        if self.ag_pending:
            self.watch_pending()
        else:
            self.stop_pending()
        if self.get_mapped():
            self.read_usage([p for p in self.usage_ids() if p not in self.usage])
        self._sync_windows(reply)

    def keep(self):
        """What's known of the host, kept for the next section made of it (_KEPT)."""
        import copy as _copy
        _KEPT[_kept_key(self.where)] = {f: _copy.copy(getattr(self, f)) for f in KEPT_FIELDS}

    def _sync_windows(self, reply):
        """Sync open Baude windows showing this host's chats so their provider dropdown reflects the latest accounts
        and disabled state immediately."""
        win = self.get_root()
        app = win.get_application() if win is not None else None
        if app is None:
            return
        listed = [a for a in reply.get("accounts") or [] if isinstance(a, dict) and a.get("id")]
        disabled = set(reply.get("disabled") or ())
        ag_cli = bool(reply.get("antigravity_cli"))
        ag_pending = bool(reply.get("antigravity_cli_pending"))
        now = GLib.get_monotonic_time() / 1e6
        for w in app.get_windows():
            if not hasattr(w, "sync_providers"):
                continue
            host = getattr(w, "remote", None) or ((getattr(w, "agent_draft", None) or {}).get("host"))
            if host is None:
                if self.here:
                    w.sync_providers()
            elif getattr(host, "where", None) == self.where or (self.here and wire.is_local(getattr(host, "where", None))):
                host.accounts_said = (now, listed, disabled, ag_cli, ag_pending)
                w.sync_providers()

    def toast(self, text):
        dialog = self.get_ancestor(Adw.PreferencesDialog)
        if dialog is not None:
            dialog.add_toast(Adw.Toast(title=text, timeout=3))

    def usage_ids(self):
        """The subscriptions whose usage is read, by usage key: Claude's CLI's own sign-in (where the host has claude),
        each Claude account, Codex's CLI's own sign-in (where the host has codex), each Codex account."""
        return [*([""] if self.claude_cli else []), *(a["id"] for a in self.accounts if a["provider"] == "claude"),
                *([CODEX_CLI] if self.cli_card("codex") else []),
                *(a["id"] for a in self.accounts if a["provider"] == "codex" and self.codex_usage),
                *([ANTIGRAVITY_CLI] if self.cli_card("antigravity") else []),
                *(a["id"] for a in self.accounts if a["provider"] == "antigravity")]

    def cli_card(self, provider):
        """Whether a provider's CLI's own sign-in has a card: the host has its program (Codex's: and reads its usage;
        Antigravity's: and its CLI default is signed in)."""
        if provider == "claude":
            return self.claude_cli
        if provider == "antigravity":
            return provider not in self.missing and self.antigravity_cli
        return provider not in self.missing and self.codex_usage

    def drawn(self):
        """What the cards are drawn from: drawn again when it changes."""
        return (self.accounts, self.claude_cli, self.antigravity_cli, self.missing, self.codex_usage,
                self.disabled, self.auto, self.resumes)

    def fill(self, error=None):
        """Its rows made again: a row for each subscription (each provider's CLI default first), else its error's."""
        self.shown = None if error else self.drawn()
        self.bars, self.entries, self.error_row = {}, [], None
        if error:
            self.error_row = Adw.ActionRow(title=GLib.markup_escape_text(error), sensitive=False)
            self.entries = [Entry(self, None, None, error, self.error_row)]
        else:
            # (a provider the host has none of: no row at all, nor what it'd need; Dependencies says that, and Add
            # Subscription… greys what can't be added: BaudeInternal#381)
            for provider, _title, _logo in PROVIDERS:
                if self.cli_card(provider):
                    self.entries.append(self.card(provider, None))
                for account in self.accounts:
                    if account["provider"] == provider:
                        self.entries.append(self.card(provider, account))
            for key in self.bars:
                self.fill_bars(key, quiet=True)
        self.changed()

    def card(self, provider, account):
        """A subscription's ledger row (its Entry): its provider's logo, its name, its host's tag (shown where the row
        isn't under its host's heading) and Disabled where it is, at its top left; its limits, two to a line, each the
        context bar with its percentage and when it resets (limit_lines); ⋮ (an account's: Rename…, Sign In Again…
        or Replace Token…; every row's: Disable or Enable, Auto Disable on Exhaustion, Auto Resume on Reset; an
        account's: Remove…)."""
        from widgets import host_tag
        key = account["id"] if account else "" if provider == "claude" else \
            ANTIGRAVITY_CLI if provider == "antigravity" else CODEX_CLI
        named = account["name"] if account else wording.say("subscriptions.cli_default")
        row = Adw.ActionRow(activatable=False)
        who = Gtk.Box(spacing=8, valign=Gtk.Align.START, margin_top=12)
        who.append(Gtk.Image.new_from_file(os.path.join(icons.folder("models"), "baude-model-%s-symbolic.svg" % next(
            logo for p, _t, logo in PROVIDERS if p == provider))))
        who.append(Gtk.Label(label=named, xalign=0, ellipsize=Pango.EllipsizeMode.END))
        row.tag, row.here = host_tag(self.host, apart=True), self.here  # (this machine's: never tagged)
        who.append(row.tag)
        if key in self.disabled:
            who.append(Gtk.Label(label=wording.say("subscriptions.disabled"), css_classes=["dim-label"]))
        row.add_prefix(who)
        row.update_property([Gtk.AccessibleProperty.LABEL], [named])
        if provider == "antigravity" or provider == "claude" or self.codex_usage:
            bars = Gtk.Grid(column_spacing=20, row_spacing=8, column_homogeneous=True,
                            margin_top=10, margin_bottom=10, valign=Gtk.Align.CENTER)
            bars.set_hexpand(False)  # (its bars' hexpand not taken up: every row's limits as wide, in line)
            row.add_suffix(LedgerBars(bars))
            self.bars[key] = bars
        menu = self.account_menu(provider, key, account)
        menu.set_valign(Gtk.Align.START)
        menu.set_margin_top(6)
        row.add_suffix(menu)
        return Entry(self, provider, key, named, row)

    def fill_bars(self, profile, quiet=False):
        """A row's usage as last read (limit_lines); else what was said instead. Till it's first read here, the
        host's last reading greyed (Checking… where it has none). What it's sorted by kept (quiet: not said)."""
        bars = self.bars.get(profile)
        entry = next((e for e in self.entries if e.key == profile), None)
        if bars is None or entry is None:
            return
        read = self.usage.get(profile)
        stale = read is None and profile in self.last
        bars.set_opacity(STALE_OPACITY if stale else 1)
        if stale:
            read = self.last[profile]
        if profile == ANTIGRAVITY_CLI or any(a["id"] == profile and a["provider"] == "antigravity"
                                                  for a in self.accounts):
            tracked = self.tracked.get(profile)
            read = read if read is not None else (tracked if _has_cost(tracked) else None)
        entry.limits = limit_lines(bars, read, as_of=None if stale else self.as_of.get(profile))
        said = not entry.limits and bars.get_first_child() is not None and bars.get_first_child().get_next_sibling() is None
        bars.set_valign(Gtk.Align.START if said else Gtk.Align.CENTER)  # (one line said instead: on a line with the
        bars.set_margin_top(14 if said else 10)                         #  name and ⋮, the row no higher than that)
        bars.set_margin_bottom(14 if said else 10)
        if not quiet:
            self.changed()

    def account_menu(self, provider, key, account):
        """A card's ⋮: an account's Rename… and Sign In Again… (Replace Token…); every card's Disable (Enable, where
        it's disabled), Auto Disable on Exhaustion and Auto Resume on Reset, each checked where it's on; an account's Remove…."""
        actions = Gio.SimpleActionGroup()
        menu = Gio.Menu()
        off = key in self.disabled
        limit_actions = [("auto", wording.say("subscriptions.auto_disable"),
                          lambda page, _a: page.switch("auto_disable", provider, key, key not in page.auto)),
                         ("resume", wording.say("subscriptions.auto_resume"),
                          lambda page, _a: page.switch("auto_resume", provider, key, key not in page.resumes))]
        # (Antigravity's too: its quota notice stops a turn as Claude's and Codex's limits do, BaudeInternal#346)
        sections = [[("rename", wording.say("common.rename"), rename),
                     ("again", wording.say("subscriptions.replace_token") if account["kind"] == "token" else
                      wording.say("subscriptions.sign_in_again"), sign_in_again)] if account else [],
                    [("disable", wording.say("subscriptions.enable" if off else "subscriptions.disable"),
                      lambda page, _a: page.switch("disable", provider, key, not off)),
                     *limit_actions],
                    [("remove", wording.say("common.remove"), remove)] if account else []]
        for items in sections:
            if not items:
                continue
            section = Gio.Menu()
            for name, label, action in items:
                act = Gio.SimpleAction.new_stateful(name, None, GLib.Variant("b", key in (
                    self.auto if name == "auto" else self.resumes))) if name in ("auto", "resume") else \
                    Gio.SimpleAction(name=name)
                act.connect("activate", lambda *_a, f=action: f(self, account))
                actions.add_action(act)
                section.append(label, f"account.{name}")
            menu.append_section(None, section)
        more = Gtk.MenuButton(icon_name="view-more-symbolic", menu_model=menu, valign=Gtk.Align.CENTER,
                              tooltip_text=wording.say("subscriptions.more_tip"), css_classes=["flat"])
        more.insert_action_group("account", actions)
        return more

    def switch(self, what, provider, key, on):
        """A subscription's (usage key's) switch turned on or off on the host (what: disable, auto_disable, auto_resume); this
        machine's: Meta's box as its subscription is now (meta.subscription_off)."""
        def then(reply):
            if reply.get("error"):
                self.toast(reply["error"])
            if self.here:
                import meta
                for chat in list(meta.CHATS):
                    chat.model_changed()
        self.ask({"what": what, "provider": provider,
                  "id": "" if key in (CODEX_CLI, ANTIGRAVITY_CLI) else key, "on": on}, then)

    def shown_now(self, *_):
        """The page in front: its subscriptions' usage read now and every USAGE_S till it isn't; its list asked for
        again, with what the host has of each provider's program (something installed since it was last asked:
        BaudeInternal#329), unless it was just now."""
        if time.monotonic() - getattr(self, "listed_at", 0.0) >= 2:
            self.listed_at = time.monotonic()
            self.ask({"what": "list"})
        self.read_usage(self.usage_ids())
        self.watch_pending()
        window = self.get_root()
        if window is not None and self.window_watch is None:
            self.window_watch = (window, window.connect("notify::is-active", self.window_changed))
        self.window_changed()

    def watch_pending(self):
        if self.ag_pending and self.pending_timer is None and self.get_mapped():
            self.pending_timer = GLib.timeout_add(PENDING_S * 1000, self.retry_pending)

    def stop_pending(self):
        if self.pending_timer is not None:
            GLib.source_remove(self.pending_timer)
            self.pending_timer = None

    def retry_pending(self):
        self.pending_timer = None
        if self.ag_pending and self.get_mapped():
            self.ask({"what": "list"})
        return False

    def window_changed(self, *_):
        """The timer runs only while the page's window is in front (not minimised or hidden behind others)."""
        window = self.get_root()
        if window is not None and window.is_active() and self.get_mapped():
            if self.timer is None:
                self.timer = GLib.timeout_add_seconds(USAGE_S, self.tick)
        else:
            self.stop_timer()

    def stop_timer(self):
        if self.timer is not None:
            GLib.source_remove(self.timer)
            self.timer = None

    def hidden(self, *_):
        self.stop_timer()
        self.stop_pending()
        if self.window_watch is not None:
            window, handler = self.window_watch
            window.disconnect(handler)
            self.window_watch = None

    def tick(self):
        self.read_usage(self.usage_ids())
        return True

    def read_usage(self, profiles):
        """Each subscription's (profile's) usage asked of the host, one ask at a time each; its card's bars drawn
        again from the answer."""
        for profile in profiles:
            if profile in self.reading:
                continue
            self.reading.add(profile)

            def done(reply, profile=profile):
                self.reading.discard(profile)
                self.usage[profile], self.as_of[profile] = _read(reply)
                self.keep()
                self.fill_bars(profile)
            self.ask({"what": "usage", "provider": "antigravity", "id": ""} if profile == ANTIGRAVITY_CLI else
                     {"what": "usage", "provider": "codex", "id": ""} if profile == CODEX_CLI else
                     {"what": "usage", "id": profile}, done)


def _has_cost(tracked):
    return isinstance(tracked, dict) and isinstance(tracked.get("cost_usd"), (int, float))


def _read(reply):
    """A usage answer as a card draws it: (its limits, else what to say instead; when its chats' turns last said
    them, where that's what they are, else None)."""
    if reply.get("error"):
        return reply["error"], None
    if "tracked" in reply:
        limits = _limits(reply["usage"]) if reply.get("usage") else []
        tracked = reply.get("tracked")
        if limits or _has_cost(tracked):
            return {"limits": limits, "tracked": tracked}, reply.get("as_of")
        return wording.say("subscriptions.usage_unavailable"), None
    if reply.get("usage"):
        return _limits(reply["usage"]), reply.get("as_of")
    return wording.say("subscriptions.no_limits" if reply.get("api_key") else "subscriptions.after_turn"
                       if reply.get("after_turn") else "subscriptions.usage_unavailable"), None


class LedgerBars(Gtk.Widget):
    """A row's limits LEDGER_W wide where there's room, every row's in line; narrower where there isn't, never pushing
    Settings past its window (#701's follow-up)."""

    def __init__(self, child):
        super().__init__(valign=Gtk.Align.CENTER)
        from chatparts import WidthLayout
        self.set_layout_manager(WidthLayout())
        child.set_parent(self)
        self.child = child

    def width_of(self, least, natural):
        return least, max(natural, LEDGER_W)

    def do_dispose(self):
        if self.child is not None:
            self.child.unparent()
            self.child = None


class Entry:
    """A subscription as Subscriptions lays it out: its row, and what that's sorted and grouped by (its host's section,
    provider, usage key, name, limits as last drawn [(key, name, percent, resets)]). An error's: no provider."""

    def __init__(self, section, provider, key, name, row):
        self.section, self.provider, self.key, self.name, self.row = section, provider, key, name, row
        self.host, self.error, self.limits = section.host, provider is None, []

    def most_used(self):
        """How much of its most used limit is used."""
        return max((p for _k, _n, p, _r in self.limits), default=0)

    def weekly_used(self):
        """How much of its week is used (what Sort By Usage goes by: the week says how much it's really been used, the
        5 hours only lately); its most used limit where it has no weekly one."""
        weekly = [p for k, _n, p, _r in self.limits if "seven_day" in (k or "") or "week" in (k or "")]
        return max(weekly) if weekly else self.most_used()

    def unread(self):
        return not self.limits

    def next_reset(self):
        """When its first limit to reset resets (seconds since 1970), or None."""
        now = time.time()
        return min((r for *_x, r in self.limits if isinstance(r, (int, float)) and r > now), default=None)

    def exhausted(self):
        """Whether a limit that stops it is used up (accounts.limits_exhausted: Claude's whole subscription's, any of
        Codex's or Antigravity's)."""
        from baudelib import accounts
        return not self.error and accounts.limits_exhausted([(k, p) for k, _n, p, _r in self.limits], self.provider)


def open_subscriptions(win):
    """Settings opened (Baude's or Record's, its win.settings) on its Subscriptions page."""
    win.activate_action("win.settings", None)
    dialog = win.get_visible_dialog()
    if isinstance(dialog, Adw.PreferencesDialog):
        page = next((p for p in _pages(dialog) if isinstance(p, Page)), None)
        if page is not None:
            dialog.set_visible_page(page)


def _pages(dialog):
    from widgets import walk
    return [w for w in walk(dialog) if isinstance(w, Adw.PreferencesPage)]


def usage_account(win):
    """Whose usage win's ☰ usage row shows: (where, provider, account id, "" for the CLI's own sign-in; None for the one
    a new chat there takes): the chat's (its window's usage_account: the account it actually runs under, its model's
    provider's, on its host), else, with no chat on a Claude or Codex model (Record's), the account a new chat on the
    default model (Claude's) takes on the host picked beside New session."""
    chat = getattr(win, "usage_account", None)
    found = chat() if chat is not None else None
    return found or (win.terminal_host()[0], "claude", None)


class MenuUsage(Gtk.Button):
    """☰'s usage row (Baude's and Record's): the subscription the chat runs under (usage_account), its name, then its
    limits one to a line as its Subscriptions row has them (limit_lines), read as ☰ opens (again once USAGE_S has
    passed, after an answer or an error, or at once for another subscription); the host's last reading greyed till then,
    else a placeholder as high as two limits. It's in ☰ as ☰ opens, as wide as the longest limit a host can say needs
    at the viewer's clock and text size (fit; MENU_USAGE_W at least) whatever it shows (a longer name cut with …), so the
    menu opens at its final width and keeps it, even as the row goes. An answer that comes after the subscription shown has changed
    (or after a newer ask) is dropped. Where the host has no such subscription its item is out of section (so no rule
    is drawn round nothing), from the next opening on before ☰ shows. A click opens Settings → Subscriptions. Holds its
    window weakly."""

    def __init__(self, win, popover, section):
        super().__init__(css_classes=["flat", "baude-menu-usage"], hexpand=True)
        import weakref
        self.win = weakref.ref(win)
        self.popover, self.section = popover, section
        inside = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6, margin_top=4, margin_bottom=4)
        self.name = Gtk.Label(xalign=0, ellipsize=3, max_width_chars=1, css_classes=["heading"])
        self.bars = Gtk.Grid(row_spacing=6)
        inside.append(self.name)
        inside.append(self.bars)
        self.set_child(inside)
        self.inside, self.chars = inside, 1
        self.read_at, self.target, self.ticket, self.profile, self.none_for = 0.0, None, 0, None, None
        self.pending_timer = None
        self.connect("clicked", MenuUsage._clicked, popover)
        popover.connect("show", lambda *_: self.refresh())
        popover.connect("closed", lambda p: (self.stop_pending(), p.get_child().set_size_request(-1, -1)))  # (held while open: shown)
        self.set_visible(False)

    @staticmethod
    def _clicked(self, popover):
        popover.popdown()
        if (win := self.win()) is not None:
            open_subscriptions(win)

    def shown(self, on):
        """The row in ☰ (its item in its section, the row there) or out of it."""
        if on and self.section.get_n_items() == 0:
            item = Gio.MenuItem()
            item.set_attribute_value("custom", GLib.Variant.new_string("usage"))
            self.section.append_item(item)
            self.popover.add_child(self, "usage")
        elif not on and self.section.get_n_items():
            if self.popover.get_mapped():  # (taken out of ☰ while it's open: it keeps its width)
                inside = self.popover.get_child()
                inside.set_size_request(inside.get_width(), -1)
            if self.get_parent() is not None:
                self.popover.remove_child(self)
            self.section.remove(0)
        self.set_visible(on)

    def refresh(self):
        import time
        win = self.win()
        if win is None:
            return
        target = usage_account(win)
        if target != self.target:
            self.target, self.profile, self.read_at = target, None, 0.0
            self.placeholder()
        if target != self.none_for:  # (in ☰ as it opens: not added once it's open, widening or moving it)
            self.shown(True)
            self.fit()
        if time.monotonic() - self.read_at < USAGE_S:
            return
        self.stop_pending()
        self.ticket += 1
        ticket = self.ticket
        self.read_at = time.monotonic()  # (asked: not again till USAGE_S has passed, whatever it answers)
        Ask(target[0], {"what": "list"}, lambda reply: self.listed(ticket, target, reply))

    def fit(self):
        """Its width (as it's in ☰, at the viewer's text size), for good: room for the longest limit line a host can
        say, Week and resets in 2h 59m as limit_lines draws it, beside its padding; MENU_USAGE_W at least."""
        line = Gtk.Box(spacing=6)  # (a line as limit_lines draws it)
        line.append(Gtk.Label(label=wording.say("subscriptions.week"), css_classes=["caption"]))
        line.append(Gtk.Label(label=wording.say("subscriptions.resets_in", time=wording.say(
            "time.hours_minutes", hours=2, minutes=59)), css_classes=["caption"]))
        self.set_size_request(-1, -1)
        pad = self.measure(Gtk.Orientation.HORIZONTAL, -1)[1] - self.inside.measure(Gtk.Orientation.HORIZONTAL, -1)[1]
        text = max(MENU_USAGE_W - pad, line.measure(Gtk.Orientation.HORIZONTAL, -1)[1])
        self.set_size_request(pad + text, -1)
        probe = Gtk.Label(css_classes=["dim-label"])
        metrics = probe.get_pango_context().get_metrics(None, None)  # (as a label counts its characters)
        char = max(metrics.get_approximate_char_width(), metrics.get_approximate_digit_width()) / Pango.SCALE
        self.chars = max(1, int(text / char))  # (what's said in its place wraps within it: limit_lines)

    def placeholder(self):
        """Till the first answer: Checking… over two empty limits, as high as two limits are."""
        self.name.set_label(wording.say("subscriptions.checking"))
        self.name.set_visible(True)
        limit_lines(self.bars, [("", " ", 0, None)] * 2, columns=1, narrow=self.chars)
        for cell in list(_children(self.bars)):
            line, meter = cell.get_first_child(), cell.get_last_child()
            line.set_opacity(0)  # (no name nor 0%: only the line's height kept)
            meter.set_text("")
        self.bars.set_opacity(STALE_OPACITY)

    def current(self, ticket, target):
        """Whether an answer to ask ticket (for target: usage_account's) is still the one to show."""
        win = self.win()
        return win is not None and ticket == self.ticket and target == self.target == usage_account(win)

    def listed(self, ticket, target, reply):
        if not self.current(ticket, target):
            return False
        if reply.get("error") or "accounts" not in reply:
            self.name.set_label("")
            self.show_read(None, reply.get("error") or wording.say("host_status.no_answer"))
            return False
        where, provider, profile = target
        accounts = [a for a in reply["accounts"] if a.get("provider") == provider]
        if profile is None:
            profile = (reply.get("defaults") or {}).get(provider, "")
        account = next((a for a in accounts if a["id"] == profile), None)
        if account is None:
            profile = ""
        cli = reply.get("claude_cli", True) if provider == "claude" else \
            provider not in (reply.get("missing") or {}) and \
            (bool(reply.get("antigravity_cli")) if provider == "antigravity" else bool(reply.get("codex_usage")))
        if account is None and not cli:
            if provider == "antigravity" and reply.get("antigravity_cli_pending"):
                self.none_for = None
                self.read_at = 0.0
                self.shown(False)
                self.retry_pending(ticket, target)
                return False
            self.stop_pending()
            self.none_for = target
            self.shown(False)
            return False
        self.stop_pending()
        self.none_for = None
        was, self.profile = self.profile, profile
        self.name.set_label(account["name"] if account else wording.say("subscriptions.cli_default"))
        key = CODEX_CLI if provider == "codex" and not profile else \
            ANTIGRAVITY_CLI if provider == "antigravity" and not profile else profile
        last = (reply.get("last_usage") or {}).get(key)
        if provider == "antigravity":
            tracked = (reply.get("antigravity_usage") or {}).get(key)
            limits = _limits(last["usage"]) if last and last.get("usage") else []
            last = {"limits": limits, "tracked": tracked} if limits or _has_cost(tracked) else None
        if was != profile:  # (the placeholder's, or another's reading: the host's last of this one, greyed, till it's read)
            self.show_read(last if provider == "antigravity" else
                           _limits(last["usage"]) if last and last.get("usage") else None, None, stale=True)
        else:
            self.name.set_visible(True)
            self.shown(True)
        Ask(where, {"what": "usage", "provider": provider, "id": profile},
            lambda r: self.read(ticket, target, profile, r))
        return False

    def read(self, ticket, target, profile, reply):
        if not self.current(ticket, target) or profile != self.profile:
            return False
        read, as_of = _read(reply)
        self.show_read(read if isinstance(read, (list, dict)) else None,
                       None if isinstance(read, (list, dict)) else read, as_of=as_of)
        return False

    def stop_pending(self):
        if self.pending_timer is not None:
            GLib.source_remove(self.pending_timer)
            self.pending_timer = None

    def retry_pending(self, ticket, target):
        self.stop_pending()
        if not self.popover.get_mapped():
            return

        def again():
            self.pending_timer = None
            if self.popover.get_mapped() and self.current(ticket, target):
                Ask(target[0], {"what": "list"}, lambda reply: self.listed(ticket, target, reply))
            return False
        self.pending_timer = GLib.timeout_add(PENDING_S * 1000, again)

    def show_read(self, limits, said, stale=False, as_of=None):
        self.bars.set_opacity(STALE_OPACITY if stale else 1)
        limit_lines(self.bars, limits if limits is not None else said, as_of=as_of, columns=1, narrow=self.chars)
        self.name.set_visible(bool(self.name.get_label()))
        self.shown(True)


def _children(widget):
    child = widget.get_first_child()
    while child is not None:
        yield child
        child = child.get_next_sibling()


def attach_menu_usage(win, menu_button, section):
    """☰'s usage row in section (a Gio.Menu of menu_button's model, its own): a MenuUsage in its popover, its item put
    in as it's shown."""
    return MenuUsage(win, menu_button.get_popover(), section)


def _limits(usage):
    """The wire's UsageLimits as a card draws them: [(key, name, percent, resets)]."""
    return [(u.get("key", ""), u["name"], u["percent"], u.get("resets")) for u in usage]


class _Fields(Gtk.Box):
    """A dialog's form, its rows stacked: Tab goes through them top to bottom, but last (a row, or None) after all the
    others (an Add account dialog's tabs: Tab from the account name goes past them to the box picked)."""

    def __init__(self, **kw):
        super().__init__(**kw)
        self.last = None

    def do_focus(self, direction):
        if direction not in (Gtk.DirectionType.TAB_FORWARD, Gtk.DirectionType.TAB_BACKWARD):
            return Gtk.Box.do_focus(self, direction)
        rows = list(_children(self))
        if self.last in rows:
            rows.remove(self.last)
            rows.append(self.last)
        if direction == Gtk.DirectionType.TAB_BACKWARD:
            rows.reverse()
        if (at := self.get_focus_child()) in rows:
            if at.child_focus(direction):
                return True
            rows = rows[rows.index(at) + 1:]
        return any(row.child_focus(direction) for row in rows)


def _form(page, heading, submit_label):
    """An AlertDialog over page whose form (returned with its status line and submit button) stays open till what's
    sent is done: Close is its only response."""
    dialog = Adw.AlertDialog(heading=heading, close_response="cancel")
    form = _Fields(orientation=Gtk.Orientation.VERTICAL, spacing=8, width_request=360)  # (room for the token's hint)
    status = Gtk.Label(xalign=0, wrap=True, selectable=True, visible=False)
    submit = Gtk.Button(label=submit_label, css_classes=["suggested-action"])
    dialog.set_extra_child(form)
    dialog.add_response("cancel", wording.say("common.close"))

    def say(text):
        status.set_text(text or "")
        status.set_visible(bool(text))
    return dialog, form, status, submit, say


def _send(page, dialog, submit, say, msg, inputs=()):
    """msg sent from a dialog: closed once it's done, else why not said in it."""
    submit.set_sensitive(False)
    for w in inputs:
        w.set_sensitive(False)

    def then(reply):
        if reply.get("error"):
            say(reply["error"])
            submit.set_sensitive(True)
            for w in inputs:
                w.set_sensitive(True)
        else:
            dialog.close()
    page.ask(msg, then)


class _Source:
    """An Add account dialog's choice of how the account signs in: three linked toggles, Login (first, picked), Token
    and Folder. Token shows a password box for a token or API key (hint), the dialog's button Add account, usable once
    something's typed; Folder shows the existing signed-in folder's box (folder_hint), the button use; Login neither,
    the button sign_in."""

    def __init__(self, form, folder_hint, token_hint, submit, sign_in, use, save):
        self.submit, self.sign_in, self.use, self.changed = submit, sign_in, use, None
        self.new = Gtk.ToggleButton(label=wording.say("subscriptions.new_login"), active=True)
        self.keyed = Gtk.ToggleButton(label=wording.say("subscriptions.token_tab"), group=self.new)
        self.existing = Gtk.ToggleButton(label=wording.say("common.folder"), group=self.new)
        self.tabs = Gtk.Box(css_classes=["linked"], homogeneous=True)
        for t in (self.new, self.keyed, self.existing):
            self.tabs.append(t)
        self.token = Gtk.PasswordEntry(placeholder_text=wording.say(token_hint), show_peek_icon=True, visible=False)
        self.token.connect("activate", save)
        self.token.connect("changed", lambda *_: self.picked(False))
        self.folder = Gtk.Entry(placeholder_text=wording.say(folder_hint), visible=False)
        self.folder.connect("activate", save)
        for t in (self.keyed, self.existing):
            t.connect("toggled", lambda t: t.get_active() and self.picked())
        self.new.connect("toggled", lambda t: t.get_active() and self.picked())
        form.append(self.tabs)
        form.last = self.tabs
        form.append(self.token)
        form.append(self.folder)
        self.picked()

    def picked(self, moved=True):
        """The tab picked: its box and the dialog's button; a failed sign-in's card let go (changed), the dialog's
        own button back in place of its Try Again. moved False: only the token typed changed."""
        if moved and self.changed is not None:
            self.changed()
        keyed, on = self.keyed.get_active(), self.existing.get_active()
        self.token.set_visible(keyed)
        self.folder.set_visible(on)
        self.submit.set_label(wording.say("subscriptions.add_account" if keyed else self.use if on else self.sign_in))
        self.submit.set_sensitive(not keyed or bool(self.token.get_text().strip()))
        if moved and keyed:
            self.token.grab_focus()
        elif moved and on:
            self.folder.grab_focus()

    def path(self):
        """The folder typed, where Folder's picked; else ""."""
        return self.folder.get_text().strip() if self.existing.get_active() else ""

    def key(self):
        """The token typed, trimmed, where Token's picked; else None."""
        return self.token.get_text().strip() if self.keyed.get_active() else None

    def inputs(self):
        return (self.new, self.keyed, self.existing, self.token, self.folder)


def add_claude(page):
    """Add account (Claude): signed in with claude auth login run on the host with a folder of the account's own, a
    pasted token or API key, or an existing signed-in folder there; only a token where the host has no claude."""
    if not page.claude_cli:
        return add_claude_token(page)
    dialog, form, status, submit, say = _form(page, wording.say("subscriptions.add_claude"),
                                              wording.say("sign_in.sign_in"))
    name = Gtk.Entry(placeholder_text=wording.say("subscriptions.name_hint"))
    form.append(name)

    def save(*_):
        label = name.get_text().strip()
        if not label:
            return name.grab_focus()
        if (key := source.key()) is not None:
            if not key:
                return source.token.grab_focus()
            login.cancelled()
            return _send(page, dialog, submit, say, {"what": "add", "provider": "claude", "name": label,
                                                     "token": key}, (name, *source.inputs()))
        if source.existing.get_active():
            if not source.path():
                return source.folder.grab_focus()
            login.cancelled()
            return _send(page, dialog, submit, say, {"what": "add", "provider": "claude", "name": label,
                                                     "folder": source.path()}, (name, *source.inputs()))
        say("")
        login.start({"what": "sign_in", "provider": "claude", "name": label})
    source = _Source(form, "subscriptions.claude_folder_hint", "subscriptions.token_hint", submit, "sign_in.sign_in",
                     "subscriptions.use_folder", save)
    login = _ClaudeLogin(page, dialog, submit, (name, *source.inputs()), save)
    source.changed = login.dismiss
    for w in (login, status, submit):
        form.append(w)
    submit.connect("clicked", save)
    name.connect("activate", save)
    dialog.connect("response", lambda *_: login.stop())
    dialog.present(page)
    return dialog
    return dialog


class _ClaudeLogin(Gtk.Box):
    """A code-paste sign-in run on the host with an account's folder (claude auth login, or agy acp --login for
    Antigravity), in a dialog's form, as a card the way Codex's is (CodexLogin): a bold title (signing_in) and a line,
    then what can be done now, one step at a time. Signing in (the dialog's own button gone, its fields greyed):
    starting; then the page to open as a link, and a box for the code the page may show with Continue, the one button
    that moves it on (the code sent to it on the same connection, and what the CLI says of it under it); Cancel. The
    dialog closed once it's signed in; else why not, and Try Again (again: the dialog's own button's)."""

    def __init__(self, page, dialog, submit, inputs, again, signing_in="sign_in.signing_in"):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=6, visible=False)
        self.add_css_class("perm-card")
        self.page, self.dialog, self.submit, self.inputs, self.signing_in = page, dialog, submit, inputs, signing_in
        self.ask, self.checking = None, False
        self.title = Gtk.Label(xalign=0, wrap=True, selectable=True)
        self.body = Gtk.Label(xalign=0, wrap=True, selectable=True, visible=False)
        self.code = Gtk.Entry(hexpand=True, placeholder_text=wording.say("sign_in.code_hint"))
        self.go = Gtk.Button(label=wording.say("common.continue"), sensitive=False, css_classes=["suggested-action"])
        self.code.connect("changed", lambda e: self.go.set_sensitive(bool(e.get_text().strip())))
        self.code.connect("activate", lambda *_: self.paste())
        self.go.connect("clicked", lambda *_: self.paste())
        self.row = Gtk.Box(spacing=6, visible=False)
        self.row.append(self.code)
        self.row.append(self.go)
        self.note = Gtk.Label(xalign=0, wrap=True, selectable=True, visible=False)
        self.cancel = Gtk.Button(label=wording.say("common.cancel"))
        self.cancel.connect("clicked", lambda *_: self.cancelled())
        self.again = Gtk.Button(label=wording.say("common.try_again"), visible=False, css_classes=["suggested-action"])
        self.again.connect("clicked", again)
        self.buttons = Gtk.Box(spacing=6, halign=Gtk.Align.START)
        self.buttons.append(self.again)
        self.buttons.append(self.cancel)
        for w in (self.title, self.body, self.row, self.note, self.buttons):
            self.append(w)
        self.row.connect("notify::visible", lambda *_: self.place_cancel())

    def place_cancel(self):
        """Cancel beside Continue while there's a code to paste, else on its own line (BaudeInternal#390)."""
        home = self.row if self.row.get_visible() else self.buttons
        if self.cancel.get_parent() is not home:
            self.cancel.get_parent().remove(self.cancel)
            home.append(self.cancel)

    def say(self, title, body="", dim=False, markup=False):
        self.title.set_markup(f"<b>{html.escape(title)}</b>")
        text = body if markup else html.escape(body or "")
        self.body.set_markup(f"<span alpha='60%'>{text}</span>" if dim and text else text)
        self.body.set_visible(bool(body))

    def tell(self, text):
        """What claude said of a pasted code (dimmed), or nothing."""
        self.note.set_markup(f"<span alpha='60%'>{html.escape(text)}</span>" if text else "")
        self.note.set_visible(bool(text))

    def start(self, msg):
        self.stop()
        self.submit.set_visible(False)
        for w in self.inputs:
            w.set_sensitive(False)
        self.set_visible(True)
        self.row.set_visible(False)
        self.code.set_text("")
        self.tell("")
        self.cancel.set_visible(True)
        self.again.set_visible(False)
        self.checking = False
        self.say(wording.say(self.signing_in), wording.say("sign_in.starting"), dim=True)
        self.ask = Ask(self.page.where, msg, self.answered, self.heard)

    def heard(self, line):
        if self.ask is None:
            return False
        if m := re.search(r"https://\S+", line):
            url = html.escape(m.group(0).rstrip(".,)"))
            link = f"<a href=\"{url}\">{html.escape(wording.say('sign_in.open_page_there'))}</a>"
            self.say(wording.say(self.signing_in),
                     html.escape(wording.say("sign_in.page_there", link="\x00")).replace("\x00", link), markup=True)
            self.row.set_visible(True)
            self.code.grab_focus()
        elif not line.startswith("Opening browser") and self.checking:
            self.checking = False  # (what claude says of a pasted code: "Invalid code…", and it asks again)
            self.tell(line)
        return False

    def paste(self):
        code = self.code.get_text().strip()
        if code and self.ask is not None and self.ask.send({"what": "code", "code": code}):
            self.code.set_text("")
            self.checking = True
            self.tell(wording.say("sign_in.checking_code"))

    def answered(self, reply):
        self.ask = None
        if "accounts" in reply:
            self.page.took(reply)
        if not reply.get("error"):
            self.dialog.close()
            return False
        self.row.set_visible(False)
        self.tell("")
        self.cancel.set_visible(False)
        self.again.set_visible(True)
        self.say(wording.say("sign_in.failed"), reply["error"], dim=True)
        for w in self.inputs:
            w.set_sensitive(True)
        return False

    def cancelled(self):
        self.stop()
        self.set_visible(False)
        self.submit.set_visible(True)
        for w in self.inputs:
            w.set_sensitive(True)

    def dismiss(self):
        """A finished sign-in's card (failed) let go of, the dialog's own button back."""
        if self.ask is None and self.get_visible():
            self.cancelled()

    def stop(self):
        if self.ask is not None:
            self.ask.stop()
            self.ask = None


def add_claude_token(page):
    dialog, form, status, submit, say = _form(page, wording.say("subscriptions.add_claude"),
                                              wording.say("subscriptions.add_account"))
    name = Gtk.Entry(placeholder_text=wording.say("subscriptions.name_hint"))
    token = Gtk.PasswordEntry(placeholder_text=wording.say("subscriptions.token_hint"), show_peek_icon=True)
    submit.set_sensitive(False)
    token.connect("changed", lambda *_: submit.set_sensitive(bool(token.get_text().strip())))
    for w in (name, token, status, submit):
        form.append(w)

    def save(*_):
        if not name.get_text().strip():
            return name.grab_focus()
        if not token.get_text().strip():
            return token.grab_focus()
        _send(page, dialog, submit, say, {"what": "add", "provider": "claude", "name": name.get_text().strip(),
                                          "token": token.get_text().strip()}, (name, token))
    submit.connect("clicked", save)
    token.connect("activate", save)
    dialog.present(page)
    return dialog
    return dialog


def add_codex(page):
    dialog, form, status, submit, say = _form(page, wording.say("subscriptions.add_codex"),
                                              wording.say("sign_in.sign_in"))
    name = Gtk.Entry(placeholder_text=wording.say("subscriptions.name_hint"))
    form.append(name)

    def save(*_):
        label = name.get_text().strip()
        if not label:
            return name.grab_focus()
        if (key := source.key()) is not None:
            if not key:
                return source.token.grab_focus()
            card.cancelled()
            return _send(page, dialog, submit, say, {"what": "add", "provider": "codex", "name": label,
                                                     "token": key}, (name, *source.inputs()))
        if source.existing.get_active():
            if not source.path():
                return source.folder.grab_focus()
            card.cancelled()
            return _send(page, dialog, submit, say, {"what": "add", "provider": "codex", "name": label,
                                                     "home": source.path()}, (name, *source.inputs()))
        say("")
        card.start({"what": "sign_in", "name": label}, label)
    source = _Source(form, "subscriptions.codex_home_hint", "subscriptions.openai_key_hint", submit, "sign_in.sign_in",
                     "subscriptions.use_profile", save)
    card = CodexLogin(page, submit, (name, *source.inputs()), save)
    source.changed = card.dismiss
    for w in (card, status, submit):
        form.append(w)
    submit.connect("clicked", save)
    name.connect("activate", save)
    dialog.connect("response", lambda *_: card.stop())
    dialog.present(page)
    return dialog
    return dialog


def add_antigravity(page):
    """Add an isolated Antigravity sign-in, or use an existing Gemini directory on the host."""
    dialog, form, status, submit, say = _form(page, wording.say("subscriptions.add_antigravity"),
                                              wording.say("sign_in.sign_in"))
    name = Gtk.Entry(placeholder_text=wording.say("subscriptions.name_hint"))
    form.append(name)
    tabs = Gtk.Box(css_classes=["linked"], homogeneous=True)
    login_tab = Gtk.ToggleButton(label=wording.say("subscriptions.new_login"), active=True)
    folder_tab = Gtk.ToggleButton(label=wording.say("common.folder"), group=login_tab)
    tabs.append(login_tab)
    tabs.append(folder_tab)
    folder = Gtk.Entry(placeholder_text=wording.say("subscriptions.antigravity_folder_hint"), visible=False)
    form.append(tabs)
    form.append(folder)
    card = _ClaudeLogin(page, dialog, submit, (name, login_tab, folder_tab, folder), lambda *_: save(),
                        signing_in="subscriptions.antigravity_signing_in")
    for widget in (card, status, submit):
        form.append(widget)

    def picked(*_):
        folder.set_visible(folder_tab.get_active())
        submit.set_label(wording.say("subscriptions.use_folder" if folder_tab.get_active() else "sign_in.sign_in"))
        card.dismiss()

    def save(*_):
        label = name.get_text().strip()
        if not label:
            return name.grab_focus()
        if folder_tab.get_active():
            home = folder.get_text().strip()
            if not home:
                return folder.grab_focus()
            card.cancelled()
            return _send(page, dialog, submit, say, {"what": "add", "provider": "antigravity",
                                                     "name": label, "home": home},
                         (name, login_tab, folder_tab, folder))
        say("")
        card.start({"what": "sign_in", "provider": "antigravity", "name": label})

    folder_tab.connect("toggled", lambda button: button.get_active() and picked())
    login_tab.connect("toggled", lambda button: button.get_active() and picked())
    submit.connect("clicked", save)
    name.connect("activate", save)
    folder.connect("activate", save)
    dialog.connect("response", lambda *_: card.stop())
    dialog.present(page)
    return dialog
    return dialog


def open_page(widget, url):
    """A sign-in's page opened in this machine's browser."""
    Gtk.UriLauncher(uri=url).launch(widget.get_root(), None, None)


class Relay:
    """This machine's 127.0.0.1 at a port, while a Codex browser sign-in on another machine's host runs: the page there
    sends the browser back to that host's own 127.0.0.1 at it, which is this machine's here, so each request the
    browser makes to it is passed on to the sign-in (send(path, answered): accounts callback on its connection) and
    its page given back. ok False where the port's taken here (the address pasted instead, then)."""

    def __init__(self, port, send):
        import socket
        self.send, self.ok, self.port, self.thread = send, False, port, None
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)  # (a page just relayed leaves the port in TIME_WAIT)
        try:
            self.sock.bind(("127.0.0.1", port))
            self.sock.listen(4)
        except OSError:
            self.sock.close()
            return
        self.ok = True
        self.thread = threading.Thread(target=self._serve, daemon=True, name="codex-relay")
        self.thread.start()

    def _serve(self):
        while True:
            try:
                peer, _ = self.sock.accept()
            except OSError:
                return
            threading.Thread(target=self._one, args=(peer,), daemon=True, name="codex-relay-1").start()

    def _one(self, peer):
        import queue
        with peer:
            peer.settimeout(30)
            head = b""
            try:
                while b"\r\n\r\n" not in head and len(head) < 65536:
                    if not (got := peer.recv(4096)):
                        return
                    head += got
            except OSError:
                return
            lines = head.decode("latin-1").split("\r\n")
            parts = lines[0].split(" ")
            hosts = [x.split(":", 1)[1].strip() for x in lines[1:] if x.lower().startswith("host:")]
            if hosts != [f"127.0.0.1:{self.port}"] and hosts != [f"localhost:{self.port}"]:
                return self._answer(peer, 400, "text/plain", "Bad Request")
            path = parts[1] if len(parts) == 3 and parts[0] == "GET" else ""
            if not path.startswith("/auth/callback?"):
                return self._answer(peer, 404, "text/plain", "Not Found")
            answers = queue.Queue()
            if not self.send(path, answers.put):
                return self._answer(peer, 502, "text/plain", wording.say("host_status.connection_dropped"))
            try:
                m = answers.get(timeout=150)
            except queue.Empty:
                return self._answer(peer, 504, "text/plain", wording.say("host_status.no_answer"))
            if (page := m.get("page")) is None:
                return self._answer(peer, 502, "text/plain", m.get("error") or wording.say("host_status.no_answer"))
            self._answer(peer, page["status"], page.get("type") or "text/html; charset=utf-8", page.get("body") or "",
                         page.get("location"))

    @staticmethod
    def _answer(peer, status, kind, body, location=None):
        data = body.encode("utf-8")
        head = f"HTTP/1.1 {status} {'OK' if status == 200 else 'Found' if location else 'Error'}\r\n" \
               f"Content-Type: {kind}\r\nContent-Length: {len(data)}\r\nConnection: close\r\n" + \
               (f"Location: {location}\r\n" if location else "") + "\r\n"
        try:
            peer.sendall(head.encode("latin-1", "replace") + data)
        except OSError:
            pass

    def stop(self):
        import socket
        if self.ok:
            self.ok = False
            try:
                self.sock.shutdown(socket.SHUT_RDWR)  # (wakes an accept waiting on Linux, where close alone doesn't)
            except OSError:
                pass
            self.sock.close()
            if self.thread is not threading.current_thread():
                self.thread.join(2)


class CodexLogin(Gtk.Box):
    """Codex's sign-in run on the host (codex login, by hostaccounts), in a dialog's form, as a card the way a chat's
    Sign in card is (LoginCard's look: the warning-bordered box, a bold title, a line, then what can be done now),
    drawn from its state as the host says it (ChatLogin). The browser's by default: its page's link, opened at once
    where the host is this machine's (its browser is here, and the page sends it back to codex there); for another
    machine's, the address the browser ends on is passed to the host, by this machine's 127.0.0.1 at the port taken
    for it while it runs (Relay) or pasted (a box and Send), and "Use a device code instead". The device code's: its
    page's link and the code to enter there, large, with Copy. Then signed in, as who; or failed, with why and Try
    Again (again: the dialog's own button's). Cancel lets go of its connection, which stops it there, and gives the
    dialog back its fields and button (submit, inputs)."""

    def __init__(self, page, submit, inputs, again):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=6, visible=False)
        self.add_css_class("perm-card")
        self.page, self.submit, self.inputs = page, submit, inputs
        self.ask, self.msg, self.name, self.opened, self.relay, self.waiting = None, None, "", None, None, {}
        self.method, self.seq, self.checking = "browser", 0, False
        self.title = Gtk.Label(xalign=0, wrap=True, selectable=True)
        self.body = Gtk.Label(xalign=0, wrap=True, selectable=True, visible=False)
        self.code = Gtk.Label(xalign=0, selectable=True, hexpand=True, css_classes=["device-code"])
        self.copy = Gtk.Button(label=wording.say("common.copy"), valign=Gtk.Align.CENTER, css_classes=["suggested-action"])
        self.copy.connect("clicked", lambda *_: self.copied())
        self.code_row = Gtk.Box(spacing=12, visible=False)
        self.code_row.append(self.code)
        self.code_row.append(self.copy)
        self.address = Gtk.Entry(hexpand=True, placeholder_text=wording.say("subscriptions.address_hint"))
        self.address.connect("activate", lambda *_: self.paste())
        self.go = Gtk.Button(label=wording.say("common.continue"), sensitive=False, css_classes=["suggested-action"])
        self.address.connect("changed", lambda e: self.go.set_sensitive(bool(e.get_text().strip()) and not self.checking))
        self.go.connect("clicked", lambda *_: self.paste())
        self.paste_row = Gtk.Box(spacing=6, visible=False)
        self.paste_row.append(self.address)
        self.paste_row.append(self.go)
        self.note = Gtk.Label(xalign=0, wrap=True, selectable=True, visible=False)
        self.device = Gtk.Button(label=wording.say("subscriptions.device_instead"), visible=False)
        self.device.connect("clicked", lambda *_: self.start({**self.msg, "method": "device"}, self.name))
        self.cancel = Gtk.Button(label=wording.say("common.cancel"))
        self.cancel.connect("clicked", lambda *_: self.cancelled())
        self.again = Gtk.Button(label=wording.say("common.try_again"), visible=False, css_classes=["suggested-action"])
        self.again.connect("clicked", again)
        buttons = Gtk.Box(spacing=6, halign=Gtk.Align.START)
        for w in (self.again, self.device, self.cancel):
            buttons.append(w)
        for w in (self.title, self.body, self.code_row, self.paste_row, self.note, buttons):
            self.append(w)

    def say(self, title, body="", dim=False, markup=False):
        self.title.set_markup(f"<b>{html.escape(title)}</b>")
        text = body if markup else html.escape(body or "")
        self.body.set_markup(f"<span alpha='60%'>{text}</span>" if dim and text else text)
        self.body.set_visible(bool(body))

    def tell(self, text):
        """What became of a pasted address (dimmed), or nothing."""
        self.note.set_markup(f"<span alpha='60%'>{html.escape(text)}</span>" if text else "")
        self.note.set_visible(bool(text))

    def start(self, msg, name):
        """Signing in (msg: the accounts sign_in to send; method device for the device code's), for the account named
        name."""
        self.stop()
        self.msg, self.name, self.method = {k: v for k, v in msg.items() if k != "method"}, name, msg.get("method") or "browser"
        self.submit.set_visible(False)
        for w in self.inputs:
            w.set_sensitive(False)
        self.set_visible(True)
        self.checking = False
        self.address.set_text("")
        self.tell("")
        self.show({"state": "signing_in", "method": msg.get("method") or "browser"})
        self.ask = Ask(self.page.where, msg, self.answered, state=self.show, pages=self.paged)

    def show(self, login):
        """The sign-in as the host says it now (ChatLogin)."""
        state, url, browser = login.get("state"), login.get("url"), login.get("method") != "device"
        self.code_row.set_visible(False)
        self.paste_row.set_visible(state == "signing_in" and browser and bool(url) and not self.page.here)
        if not self.paste_row.get_visible():
            self.tell("")
        self.cancel.set_visible(state == "signing_in")
        self.again.set_visible(state == "failed")
        self.device.set_visible(browser and state in ("signing_in", "failed"))
        if state == "signing_in" and not url:
            self.say(wording.say("subscriptions.codex_signing_in"),
                     wording.say("sign_in.starting" if browser else "subscriptions.requesting_code"), dim=True)
        elif state == "signing_in":
            if self.page.here and self.opened != url:
                self.opened = url
                if not login.get("opened"):  # (codex opened it itself, on macOS: not twice)
                    open_page(self, url)
            if self.page.here:
                link = f"<a href=\"{html.escape(url)}\">{html.escape(wording.say('sign_in.open_page'))}</a>"
                said = html.escape(wording.say("sign_in.browser_opened", link="\x00")).replace("\x00", link)
            else:  # (another machine's: its browser isn't here, nor maybe anywhere: the page opened here)
                link = f"<a href=\"{html.escape(url)}\">{html.escape(wording.say('sign_in.open_page_there'))}</a>"
                said = html.escape(wording.say("sign_in.page_there", link="\x00")).replace("\x00", link)
                if browser and login.get("port") and self.relay is None:
                    self.relay = Relay(login["port"], self.relayed)
                    if not self.relay.ok:
                        self.tell(wording.say("subscriptions.relay_busy"))
            self.say(wording.say("subscriptions.codex_signing_in"), said, markup=True)
            self.code.set_text(login.get("code") or "")
            self.copy.set_label(wording.say("common.copy"))
            self.code_row.set_visible(not browser and bool(login.get("code")))
        elif state == "signed_in":
            who = login.get("who")
            self.say(wording.say("subscriptions.codex_signed_in"),
                     wording.say("sign_in.as_who", who=who) if who else self.name)
        else:
            self.say(wording.say("sign_in.failed"), login.get("reason") or wording.say("subscriptions.codex_failed"),
                     dim=True)
        if state != "signing_in" or not browser:
            self.unrelay()
        return False

    def copied(self):
        self.get_clipboard().set(self.code.get_text())
        self.copy.set_label(wording.say("subscriptions.code_copied"))

    def paste(self):
        address = self.address.get_text().strip()
        if address and not self.checking and self.call(address, lambda m: GLib.idle_add(self.pasted, m)):
            self.checking = True
            self.go.set_sensitive(False)
            self.tell(wording.say("subscriptions.checking_address"))

    def call(self, url, answered):
        """An accounts callback sent on the sign-in, its answer (matched by the id it carries back) given to answered."""
        if self.ask is None:
            return False
        self.seq += 1
        self.waiting[self.seq] = answered
        if self.ask.send({"what": "callback", "url": url, "cb": self.seq}):
            return True
        self.waiting.pop(self.seq, None)
        return False

    def pasted(self, m):
        """The host's answer to a pasted address: nothing to say where codex took it (its end follows), else why not."""
        page = m.get("page") or {}
        self.checking = False
        if m.get("error"):
            self.tell(m["error"])
        elif page.get("status", 200) >= 400 and (page.get("type") or "").startswith("text/plain"):
            self.tell(page.get("body") or "")
        else:
            self.address.set_text("")
            self.tell("")
        self.go.set_sensitive(bool(self.address.get_text().strip()))
        return False

    def relayed(self, path, answered):
        """A request the browser made of this machine's 127.0.0.1, passed on to the sign-in (Relay's send)."""
        return self.call(path, answered)

    def paged(self, m):
        """An answer to a callback (Ask's thread), to the one that asked it."""
        if waiter := self.waiting.pop(m.get("cb"), None):
            waiter(m)

    def answered(self, reply):
        """Its end: signed in, or why not (the fields and Try Again back, to change the name if that's why)."""
        self.ask = None
        if "accounts" in reply:
            self.page.took(reply)
        login = reply.get("login") or ({"state": "signed_in", "who": reply.get("who")} if reply.get("signed_in") else
                                       {"state": "failed", "reason": reply.get("error"),
                                        "method": self.method})
        self.show(login)
        if login.get("state") != "signed_in":
            for w in self.inputs:
                w.set_sensitive(True)
        return False

    def cancelled(self):
        self.stop()
        self.set_visible(False)
        self.submit.set_visible(True)
        for w in self.inputs:
            w.set_sensitive(True)

    def dismiss(self):
        """A finished sign-in's card (failed) let go of, the dialog's own button back."""
        if self.ask is None and self.get_visible():
            self.cancelled()

    def unrelay(self):
        if self.relay is not None:
            self.relay.stop()
            self.relay = None

    def stop(self):
        self.unrelay()
        self.waiting = {}
        self.opened = None
        if self.ask is not None:
            self.ask.stop()
            self.ask = None


def rename(page, account):
    dialog, form, status, submit, say = _form(page, wording.say("subscriptions.rename_heading", name=account["name"]),
                                              wording.say("common.rename"))
    name = Gtk.Entry(text=account["name"], placeholder_text=wording.say("subscriptions.name_hint"))
    for w in (name, status, submit):
        form.append(w)

    def save(*_):
        if name.get_text().strip():
            _send(page, dialog, submit, say, {"what": "rename", "id": account["id"], "name": name.get_text().strip()},
                  (name,))
    submit.connect("clicked", save)
    name.connect("activate", save)
    dialog.present(page)
    return dialog


def sign_in_again(page, account):
    if account["kind"] == "token":
        dialog, form, status, submit, say = _form(page, wording.say("subscriptions.replace_heading",
                                                                    name=account["name"]), wording.say("common.save"))
        token = Gtk.PasswordEntry(placeholder_text=wording.say("subscriptions.token_hint"), show_peek_icon=True)
        for w in (token, status, submit):
            form.append(w)

        def save(*_):
            _send(page, dialog, submit, say, {"what": "token", "id": account["id"], "token": token.get_text().strip()},
                  (token,))
        submit.connect("clicked", save)
        token.connect("activate", save)
        dialog.present(page)
        return dialog
    if account["provider"] == "claude":
        dialog, form, status, submit, say = _form(page, wording.say("subscriptions.sign_in_heading",
                                                                    name=account["name"]), wording.say("sign_in.sign_in"))
        def start(*_):
            login.start({"what": "sign_in", "id": account["id"]})
        login = _ClaudeLogin(page, dialog, submit, (), start)
        for w in (login, status, submit):
            form.append(w)
        submit.connect("clicked", start)
        dialog.connect("response", lambda *_: login.stop())
        dialog.present(page)
        start()  # (nothing to fill in: signing in at once, not a Sign In to press first, BaudeInternal#389)
        return dialog
    if account["provider"] == "antigravity":
        dialog, form, status, submit, say = _form(page, wording.say("subscriptions.sign_in_heading",
                                                                    name=account["name"]), wording.say("sign_in.sign_in"))
        card = _ClaudeLogin(page, dialog, submit, (), lambda *_: start(),
                            signing_in="subscriptions.antigravity_signing_in")
        def start(*_):
            card.start({"what": "sign_in", "provider": "antigravity", "id": account["id"]})
        for widget in (card, status, submit):
            form.append(widget)
        submit.connect("clicked", start)
        dialog.connect("response", lambda *_: card.stop())
        dialog.present(page)
        start()  # (#389)
        return dialog
    dialog, form, status, submit, say = _form(page, wording.say("subscriptions.sign_in_heading", name=account["name"]),
                                              wording.say("sign_in.sign_in"))
    if (dep := page.missing.get("codex")) is not None:  # (its program isn't on the host: nothing to sign in with)
        from depsview import row
        rows = Gtk.ListBox(selection_mode=Gtk.SelectionMode.NONE, css_classes=["boxed-list"])
        rows.append(row(dep, deps.title(dep, title_of("codex")), page.get_ancestor(Adw.PreferencesDialog)))
        form.set_size_request(480, -1)  # (room for the command beside the title)
        form.append(rows)
        dialog.present(page)
        return dialog
    card = CodexLogin(page, submit, (), lambda *_: card.start({"what": "sign_in", "id": account["id"]},
                                                               account["name"]))
    for w in (card, status, submit):
        form.append(w)
    submit.connect("clicked", lambda *_: card.start({"what": "sign_in", "id": account["id"]}, account["name"]))
    dialog.connect("response", lambda *_: card.stop())
    dialog.present(page)
    card.start({"what": "sign_in", "id": account["id"]}, account["name"])  # (#389)
    return dialog


def remove(page, account):
    dialog = Adw.AlertDialog(heading=wording.say("subscriptions.remove_heading", name=account["name"]),
                             close_response="cancel")
    dialog.add_response("cancel", wording.say("common.cancel"))
    dialog.add_response("remove", wording.say("common.remove"))
    dialog.set_response_appearance("remove", Adw.ResponseAppearance.DESTRUCTIVE)
    dialog.connect("response", lambda _d, r: r == "remove" and page.ask({"what": "remove", "id": account["id"]}))
    dialog.present(page)
    return dialog


def replace_token(where, profile, token, done, session=None):
    """A chat's Claude account's token replaced on its host (where): done(error or None); session: the chat it's
    for there, whose sign-in its host puts right."""
    return Ask(where, {"what": "token", "id": profile, "token": token, **({"session": session} if session else {})},
               lambda r: done(r.get("error")) and False)
