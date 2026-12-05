"""The Docker view (DockerView: ☰ → Docker, Baude's and Record's), laid out as the Kubernetes view is: its categories
in the sidebar (Containers, running and all; Images; Volumes; Networks; Compose Projects), a category's objects in a
table, an object inspected beside it (JSON or YAML), its log followed and a shell in a container in the dock under
them, and a container or Compose project started, stopped, restarted or removed (a remove asked first). It's a thin
client: everything it shows and does is asked of the host picked in the window's host dropdown (this machine's own
too), through the wire's docker and docker_follow ops (baudelib/hostdocker.py); a shell is a terminal run there
(the terminal op), its command the host's. Its window is a host (what it asks of one: input, to focus when it
closes)."""
import time

import gi  # noqa: E402

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gio, GLib, Gtk, Pango  # noqa: E402

from widgets import load_settings, save_settings  # noqa: E402
from pickers import ellipsize_dropdown  # noqa: E402
from baudelib import wire, wording  # noqa: E402
import kubehost  # noqa: E402
from kubedock import LogsTab, ShellTab  # noqa: E402
from kubeview import KubeRow, ResourceView  # noqa: E402

HEADINGS = {"running": "docker.remove_container_heading", "containers": "docker.remove_container_heading",
            "images": "docker.remove_image_heading", "volumes": "docker.remove_volume_heading",
            "networks": "docker.remove_network_heading", "compose": "docker.remove_compose_heading"}
BODIES = {"images": "docker.remove_image_body", "volumes": "docker.remove_volume_body",
          "networks": "docker.remove_network_body", "compose": "docker.remove_compose_body"}
LABELS = {"start": "new_session.start", "stop": "common.stop", "restart": "shared_settings.restart",
          "remove": "common.remove"}
DOING = {"start": "docker.starting", "stop": "docker.stopping", "restart": "docker.restarting",
         "remove": "docker.removing"}


class DockerLogs(LogsTab):
    """A container's or a Compose project's log in the dock, followed (docker logs -f, run by the host), as a pod's is:
    follow, wrap, find."""

    def __init__(self, dock, host, context, page, row):
        super().__init__(dock, host, context, context, row["name"], [(row["name"], False)], 0)
        self.page, self.oid = page, row["id"]
        self.previous.set_visible(False)
        self.container.set_visible(False)

    def start(self):
        self.stop()
        self.logs.load("", "pod.log")
        self.follow_logs(True)
        self.tail = kubehost.Follow(self.host.where, {"what": "logs", "context": self.pod_key[0], "page": self.page,
                                                      "id": self.oid}, self._end, self._text, op="docker")
        self.state.set_label(wording.say("kube.following"))

    def _end(self, tail, code, said, _removed=False):
        if tail is not self.tail:
            return
        self.tail = None
        self.state.set_label(wording.say("docker.error", error=said) if code and said else
                             wording.say("docker.exited", code=code) if code else wording.say("multiplex.ended"))


class DockerShell(ShellTab):
    """A shell in a container in the dock (Multiplex's terminal: a Bot can find it, read it and type in it), the
    command its host gave for it (docker exec -it: bash if it has it, else sh), run there."""

    def __init__(self, dock, host, context, row):
        super().__init__(dock, host, context, context, row["name"], [row["name"]], 0)
        self.argv = list(row["shell"])
        self.container.set_visible(False)

    def start(self):
        import multiplexterm
        self.stop()
        if self.show_missing():
            return
        context, _c, name = self.pod_key
        term = multiplexterm.HostedTerminal(self.host.where, argv=self.argv, title=f"{name} · {context}",
                                            on_exit=self._end, host_name=self.host.name)
        multiplexterm.Terminals.get(wire.HEAD_CLIENT).add(term)
        self.term = term
        self.slot.append(term)
        self.state.set_label("")
        term.vte.grab_focus()

    def _end(self, term, status):
        if term is self.term:
            self.state.set_label(wording.say("docker.exited", code=status))


class DockerView(ResourceView):
    """☰ → Docker: the host's Docker, laid out as the Kubernetes view is (see this module's docstring). The top bar:
    the context, a filter (Ctrl+F), Refresh. The sidebar: the categories. The table: a page's objects, sorted by any
    column; a row ends with its log, a shell (a running container's) and ⋮ (Start, Stop, Restart, Remove…, as it
    is). Selecting a row inspects it beside the table. Esc closes the picked dock tab, then the inspect, then the
    view."""
    TITLE, OUTPUT, COLUMN_SETTING, ACTIONS = "window.docker", "docker.output", "docker_hidden", "docker"
    PAGE_KEY, DETAILS_SHARE, CHARS = "key", 0.62, (60, 40)

    def __init__(self, win):
        super().__init__(win)
        self.sections, self.fault = [], None
        self.page = {"title": "Running", "key": "running", "what": "running containers"}

    def pickers(self):
        self.context_dd = ellipsize_dropdown(Gtk.DropDown.new_from_strings([]), 32)
        self.context_dd.set_tooltip_text(wording.say("docker.context_tip"))
        self.context_dd.connect("notify::selected", self.on_pick)
        return [self.context_dd]

    def details_extras(self):
        self.format_dd = Gtk.DropDown.new_from_strings(["JSON", "YAML"])
        self.format_dd.set_selected(1 if load_settings().get("docker_inspect") == "yaml" else 0)
        self.format_dd.set_tooltip_text(wording.say("docker.format_tip"))
        self.format_dd.connect("notify::selected", lambda *_: self.syncing or (
            save_settings(docker_inspect=self.fmt()), self.inspect(again=True)))
        return [self.format_dd]

    def actions(self):
        """A row's buttons: the view's actions, the row's id their target."""
        return (("logs", self.show_logs), ("shell", self.show_shell),
                *((a, lambda oid, a=a: self.act(oid, a)) for a in ("start", "stop", "restart", "remove")))

    # ---- the sidebar
    def fill_side(self, sections):
        """The host's categories: a category of several pages a heading over them, one of a page its row, with its
        icon (as the Kubernetes view's)."""
        if [s.get("title") for s in sections] == [s.get("title") for s in self.sections]:
            return
        self.sections = sections
        self.syncing = True
        while (row := self.side.get_first_child()) is not None:
            self.side.remove(row)
        for s in sections:
            pages = s.get("pages") or []
            single = len(pages) == 1 and pages[0].get("title") == s.get("title")
            if not single:
                head = Gtk.Box(spacing=8, margin_start=6, margin_end=4)
                if s.get("icon"):
                    head.append(Gtk.Image(icon_name=s["icon"]))
                head.append(Gtk.Label(label=s.get("title") or "", xalign=0, hexpand=True))
                head.add_css_class("kube-side-head")
                row = Gtk.ListBoxRow(child=head, activatable=False, selectable=False)
                row.add_css_class("kube-side-head-row")
                self.side.append(row)
            for p in pages:
                child = Gtk.Box(spacing=8, margin_start=6 if single else 30)
                if single and s.get("icon"):
                    child.append(Gtk.Image(icon_name=s["icon"]))
                child.append(Gtk.Label(label=p.get("title") or "", xalign=0, ellipsize=Pango.EllipsizeMode.END))
                row = Gtk.ListBoxRow(child=child)
                row.page = p
                self.side.append(row)
        self.syncing = False
        self.select_page_row(self.page)

    def same_page(self, a, b):
        return a["key"] == b["key"]

    # ---- opening and closing
    def open(self, context=None):
        """Show the view, on the host picked in the window's host dropdown (as ☰ → Terminal's tabs are): on context
        (else the one shown there last, else docker's current one). Out in a window of its own: that window brought
        up."""
        if self.present(context is not None):
            self.read_contexts(context)

    def read_contexts(self, context=None):
        """The host's contexts and categories asked for; the one wanted then read. Without docker there, what's
        missing shown instead."""
        host = self.host
        if self.table_stack.get_visible_child_name() == "missing":
            self.table_stack.set_visible_child_name("table")
        self.say(wording.say("kube.connecting", context=host.name))

        def got(r):
            if host is not self.host:
                return
            if r.get("missing"):
                return self.show_missing(r["missing"])
            self.fill_side(r.get("sections") or [])
            self.contexts = r.get("contexts") or []
            names = [c["name"] for c in self.contexts]
            if r.get("error") or not names:
                self.say(f"{host.name}: {r['error']}" if r.get("error") else wording.say("docker.no_context"))
                return
            last = load_settings().get("docker_context") if host.here else self.last_context.get(host.key())
            current = next((c["name"] for c in self.contexts if c.get("current")), None)
            want = context if context in names else last if last in names else current or names[0]
            self.syncing = True
            self.context_dd.set_model(Gtk.StringList.new(names))
            self.context_dd.set_selected(names.index(want))
            self.syncing = False
            self.switch_context(want)
        host.ask("docker", {"what": "contexts"}, got)

    def forget_host(self):
        self.syncing = True
        self.context_dd.set_model(Gtk.StringList.new([]))
        self.syncing = False

    def refresh(self):
        if self.fault is None:
            super().refresh()

    def on_pick(self, dd, _pspec):
        if self.syncing or not self.contexts:
            return
        GLib.idle_add(lambda: self.switch_context(self.contexts[dd.get_selected()]["name"]) and False)

    def switch_context(self, name):
        self.context = name
        if self.host.here:
            save_settings(docker_context=name)
        else:
            self.last_context[self.host.key()] = name
        self.hide_details()
        self.dock.close_all()
        self.load(switch=True)

    # ---- a page's objects
    def load(self, quiet=False, switch=False):
        """The page's objects read (switch: another context or page, so the table fades till they're in)."""
        if not self.context:
            return
        page, context, gen = self.page, self.context, self.reading(quiet, switch)
        self.host.ask("docker", {"what": "list", "context": context, "page": page["key"]},
                      lambda r: self._loaded(gen, page, r))

    def _loaded(self, gen, page, r):
        if gen != self.generation:
            return
        self.loading = False
        self.refresh_btn.set_loading(False)
        self.fade.done()
        if r.get("missing"):
            return self.show_missing(r["missing"])
        if r.get("fault") or r.get("error"):
            self.fault = r.get("fault") or {"title": r["error"]}
            return self.show_error(self.fault)
        self.fault = None
        self.table_stack.set_visible_child_name("table")
        cols = r.get("columns") or []
        if self.table_page is not page or self.table_cols != cols:
            self.build_table(page, cols)
        picked = self.selected_id()
        now = time.time()
        self.store.splice(0, self.store.get_n_items(),
                          [KubeRow(list(row.get("cells") or []), list(row.get("keys") or []), dict(row, now=now))
                           for row in r.get("rows") or []])
        if picked is not None:
            for i in range(self.selection.get_n_items()):
                if self.selection.get_item(i).obj["id"] == picked:
                    self.selection.set_selected(i)
                    break
        self.update_status()

    def row_buttons(self, page):
        """A row's last column, as a pod's in the Kubernetes view: its log, a shell (a running container's), and ⋮, what
        can be done to it as it is (Start, Stop, Restart, Remove…). Each is the view's action, the row's id its
        target."""
        f = Gtk.SignalListItemFactory()

        def setup(_f, item):
            box = Gtk.Box(spacing=2, halign=Gtk.Align.END)
            logs = Gtk.Button(icon_name="baude-logs-symbolic", tooltip_text=wording.say("kube.logs"))
            shell = Gtk.Button(icon_name="utilities-terminal-symbolic", tooltip_text=wording.say("kube.shell"))
            more = Gtk.MenuButton(icon_name="view-more-symbolic")
            for b in (logs, shell, more):
                b.add_css_class("flat")
                b.add_css_class("kube-row-btn")
                box.append(b)
            item.set_child(box)

        def bind(_f, item):
            obj, box = item.get_item().obj, item.get_child()
            key = GLib.Variant("s", obj["id"])
            logs = box.get_first_child()
            shell, more = logs.get_next_sibling(), box.get_last_child()
            for b, name in ((logs, "docker.logs"), (shell, "docker.shell")):
                b.set_action_target_value(key)
                b.set_action_name(name)
            logs.set_opacity(1 if obj.get("logs") else 0)
            logs.set_can_target(bool(obj.get("logs")))
            shell.set_opacity(1 if obj.get("shell") else 0)
            shell.set_can_target(bool(obj.get("shell")))
            menu = Gio.Menu()
            for a in obj.get("actions") or []:
                entry = Gio.MenuItem.new(wording.say(LABELS[a]), None)
                entry.set_action_and_target_value(f"docker.{a}", key)
                menu.append_item(entry)
            more.set_menu_model(menu)
            more.set_opacity(1 if obj.get("actions") else 0)
            more.set_can_target(bool(obj.get("actions")))
        f.connect("setup", setup)
        f.connect("bind", bind)
        return Gtk.ColumnViewColumn(title="", factory=f, resizable=False)

    # ---- an object: inspected
    def row(self, oid):
        if self.store is None:
            return None
        for i in range(self.store.get_n_items()):
            if self.store.get_item(i).obj["id"] == oid:
                return self.store.get_item(i).obj
        return None

    def selected_id(self):
        item = self.selection.get_selected_item() if self.selection is not None else None
        return item.obj["id"] if item is not None else None

    def fmt(self):
        return "yaml" if self.format_dd.get_selected() == 1 else "json"

    def on_select(self, sel, _pspec):
        item = sel.get_selected_item()
        if item is None:
            return
        obj = item.obj
        self.show_details(obj["name"])
        if self.details_shown != obj["id"]:
            self.details_shown = obj["id"]
            self.inspect()

    def inspect(self, again=False):
        """The object selected, inspected by its host (JSON or YAML, as picked), shown beside the table."""
        oid, page, context, fmt = self.details_shown, self.table_page, self.context, self.fmt()
        if oid is None or page is None:
            return
        self.details_fade.hold()

        def got(r):
            if oid != self.details_shown or context != self.context:
                return
            self.details.load(r.get("text") or f"# {r.get('error') or ''}\n", r.get("file") or f"inspect.{fmt}")
            self.details_fade.done()
        self.host.ask("docker", {"what": "inspect", "context": context, "page": page["key"], "id": oid, "format": fmt},
                      got)

    def show_logs(self, oid):
        obj = self.row(oid)
        if obj is None or not obj.get("logs"):
            return
        key = (self.context, self.context, obj["name"])
        page = self.table_page["key"]
        if (tab := next((t for t in self.dock.all() if isinstance(t, DockerLogs) and t.pod_key == key
                         and t.page == page), None)) is not None:
            return self.dock.show(tab)
        self.show_dock()
        self.dock.add(DockerLogs(self.dock, self.host, self.context, page, obj))

    def show_shell(self, oid):
        obj = self.row(oid)
        if obj is None or not obj.get("shell"):
            return
        self.show_dock()
        self.dock.add(DockerShell(self.dock, self.host, self.context, obj))

    # ---- acting: start, stop, restart; a remove asked first
    def act(self, oid, what):
        obj = self.row(oid)
        if obj is None:
            return
        if what == "remove":
            return self.ask_remove(obj)
        self.do(obj, what)

    def ask_remove(self, obj):
        """Ask before removing it: what it is, its name, the context, and what goes with it. Nothing's removed unless
        you say Remove."""
        page, context = self.table_page["key"], self.context
        body = [wording.say("docker.on_context", context=context),
                wording.say(BODIES.get(page) or ("docker.remove_running_body" if obj.get("running") else
                                                 "docker.remove_container_body"))]
        dlg = Adw.AlertDialog(heading=wording.say(HEADINGS[page], name=obj["name"]), body="\n\n".join(body),
                              default_response="cancel", close_response="cancel")
        dlg.add_response("cancel", wording.say("common.cancel"))
        dlg.add_response("remove", wording.say("common.remove"))
        dlg.set_response_appearance("remove", Adw.ResponseAppearance.DESTRUCTIVE)
        dlg.connect("response", lambda _d, r: r == "remove" and context == self.context and self.do(obj, "remove"))
        self.dialog = dlg
        dlg.present(self.win)

    def do(self, obj, what):
        context, page = self.context, self.table_page["key"]
        self.set_note(wording.say(DOING[what], name=obj["name"]))

        def done(r):
            if context != self.context:
                return
            self.set_note(r.get("said") or r.get("error") or "")
            self.load(quiet=True)
        self.host.ask("docker", {"what": what, "context": context, "page": page, "id": obj["id"]}, done)

