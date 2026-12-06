"""tiling — Baude's main area in panes (BaudeInternal#574): chats (each a full chat: chatview.ChatView), one at
least, and beside them Multiplex terminals and hosts' Emissions, in rows and columns of any depth. Meta lays them out
(its layout and set_layout tools: Tiles.layout, Tiles.set_layout), as Meta shell (Ctrl+/) is asked to.

A layout is a tree: {"row": [node, …], "sizes": [weight, …]} (side by side), {"column": [node, …], "sizes": […]}
(one over another), or a pane: {"pane": its id} for one open already, {"kind": "chat", "chat": a chat's id} for a
chat in a new pane (no chat: a new one), or {"kind": "terminal" | "browser", "host": a host's name} for those. With one pane it's the window as it always was; with more, each has a bar over
it (its icon, title, host, ×) and the one with the keys glows inside its edge, as a tab does whose page a Bot's acting
in (#483)."""
import itertools
import sys

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk, Pango  # noqa: E402

import widgets  # noqa: E402
from baudelib import wording  # noqa: E402

KINDS = ("chat", "terminal", "browser")
ICONS = {"chat": "baude-claude-symbolic", "terminal": "utilities-terminal-symbolic",
         "browser": "web-browser-symbolic"}
_IDS = itertools.count(1)


class Tile(Gtk.Box):
    """A pane: its bar (shown while it isn't alone) over what's in it (body). close(): what closing it does (None: it
    can't be closed, the chat's)."""

    def __init__(self, tiles, kind, body, title, sub="", info=None, close=None):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, hexpand=True, vexpand=True)
        self.tiles, self.kind, self.body, self.info, self.closing = tiles, kind, body, dict(info or {}), close
        self.id = f"p{next(_IDS)}"
        self.add_css_class("tile")
        head = self.head = Gtk.Box(spacing=7, visible=False)
        head.add_css_class("tile-head")
        widgets.ensure_icons()
        head.append(Gtk.Image(icon_name=ICONS[kind]))
        self.title = Gtk.Label(label=title, xalign=0, ellipsize=Pango.EllipsizeMode.END)
        self.title.add_css_class("tile-title")
        head.append(self.title)
        self.sub = Gtk.Label(label=sub, xalign=0, ellipsize=Pango.EllipsizeMode.END, hexpand=True)
        self.sub.add_css_class("dim-label")
        head.append(self.sub)
        if close is not None:
            x = self.x = Gtk.Button(icon_name="window-close-symbolic", tooltip_text=wording.say("tiles.close"))
            x.add_css_class("flat")
            x.add_css_class("tile-close")
            x.connect("clicked", lambda *_: tiles.close(self))
            head.append(x)
        self.append(head)
        body.set_hexpand(True)
        body.set_vexpand(True)
        self.append(body)
        widgets.inside(self, under_bar=True)
        focus = Gtk.EventControllerFocus()
        focus.connect("enter", lambda *_: tiles.focused(self))
        self.add_controller(focus)
        press = Gtk.GestureClick(button=0, propagation_phase=Gtk.PropagationPhase.CAPTURE)
        press.connect("pressed", lambda *_: tiles.focused(self))
        self.add_controller(press)

    def set_title(self, title, sub=None):
        self.title.set_label(title)
        if sub is not None:
            self.sub.set_label(sub)

    def spec(self):
        view = self.info.get("view")
        return {"pane": self.id, "kind": self.kind, "title": self.title.get_label(),
                **({"host": self.info["host"]} if self.info.get("host") else {}),
                **({"chat": view.session_id} if view is not None and view.session_id else {})}


class BrowserHolder:
    """What a BrowserPane bound to a window asks of it (browserpane.BrowserWindow's part), for a pane: whether it's
    in front, and the page's title (the pane's bar's)."""

    def __init__(self, tile_of):
        self.tile_of = tile_of

    def is_active(self):
        tile = self.tile_of()
        return tile is not None and tile.get_mapped() and bool((root := tile.get_root()) and root.is_active())

    def set_title(self, title):
        if (tile := self.tile_of()) is not None:
            tile.set_title(wording.say("bot_browser.title"), title)


class Tiles(Gtk.Box):
    """The main area's panes (see the module): view (win's first chat) the first. hosts(): [(key, name)] of the hosts
    a pane can be on; remote(key): a host's Remote (None: this machine); open_chat(ref): a new ChatView, ref's chat
    opened in it (none: a new chat)."""

    def __init__(self, win, view, hosts, remote, open_chat):
        super().__init__(hexpand=True, vexpand=True)
        self.win, self.hosts, self.remote, self.open_chat = win, hosts, remote, open_chat
        self.add_css_class("tiles")
        first = self.chat_tile(view)
        self.root, self.current = first, first
        self.listeners = []  # (told of every change to the layout: the side panel, Meta)
        self.append(self.root)

    @property
    def chat(self):
        """The pane of the chat with the keys (the window's chat)."""
        return next((t for t in self.tiles() if t.info.get("view") is self.win.chat), None) or \
            next(t for t in self.tiles() if t.kind == "chat")

    def chats(self):
        return [t for t in self.tiles() if t.kind == "chat"]

    def chat_tile(self, view):
        """A pane for view (a ChatView): its tabs, its title as its own; closing it closes the chat (the last can't
        be closed)."""
        tile = Tile(self, "chat", view.tabs, view.title_label.get_label(), info={"view": view},
                    close=lambda t: self.win.chat_closed(t.info["view"]))
        view.title_label.connect("notify::label", lambda l, _p: tile.set_title(l.get_label()))
        return tile

    # ---- what's open
    def tiles(self, node=None):
        node = self.root if node is None else node
        if isinstance(node, Tile):
            return [node]
        return [t for child in split_children(node) for t in self.tiles(child)]

    def find(self, pid):
        return next((t for t in self.tiles() if t.id == pid), None)

    def focused(self, tile):
        if tile is self.current:
            return
        if self.current is not None:
            self.current.remove_css_class("tile-focus")
        self.current = tile
        if tile.kind == "chat":
            self.win.chat_focused(tile.info["view"])
        self._marks()

    def _marks(self):
        many = len(self.tiles()) > 1
        edges(self.root)
        chats = len(self.chats())
        for t in self.tiles():
            t.head.set_visible(many)
            if t.kind == "chat" and getattr(t, "x", None) is not None:
                t.x.set_visible(chats > 1)  # (the last chat stays)
            if many and t is self.current:
                t.add_css_class("tile-focus")
            else:
                t.remove_css_class("tile-focus")

    # ---- the layout
    def layout(self):
        """The layout as set_layout takes it, each pane by its id (with its kind, title and host, to read)."""
        return node_spec(self.root)

    def set_layout(self, spec):
        """The panes laid out as spec says (see the module): panes named by id kept as they are, new ones opened,
        those left out closed (never the chat's: it's an error to leave it out). Returns the layout it replaced."""
        before = self.layout()
        old = {t.id: t for t in self.tiles()}
        named = [n["pane"] for n in walk_spec(spec) if "pane" in n]
        if not any(old.get(p) is not None and old[p].kind == "chat" for p in named) and \
                not any(n.get("kind") == "chat" for n in walk_spec(spec)):
            raise ValueError(f"A chat's pane must stay in the layout (the chats' panes: "
                             f"{', '.join(t.id for t in self.chats())}).")
        if missing := [p for p in named if p not in old]:
            raise ValueError(f"No pane {', '.join(missing)}: the panes are {', '.join(old)}.")
        if len(set(named)) != len(named):
            raise ValueError("A pane can be in the layout only once.")
        for n in walk_spec(spec):  # (all checked before anything's opened or moved)
            check_node(n)
            if "pane" not in n and "row" not in n and "column" not in n:
                self._check_new(n)
        self._detach(self.root)
        self.remove(self.root)
        made = []
        try:
            self.root = self._build(spec, old, made)
        except Exception:
            for t in made:
                self._ended(t)
            for t in old.values():  # (the panes as they were: never an empty main area)
                free(t)
            self.root = self._build(revive_ids(before), old, [])
            self.append(self.root)
            self._marks()
            raise
        self.append(self.root)
        for pid, t in old.items():
            if pid not in named:
                self._ended(t)
        if self.current not in self.tiles():
            self.current = None
            self.focused(next(t for t in self.tiles() if t.kind == "chat"))
        self._marks()
        self._changed()
        return before

    def open(self, kind, host=None, side="right", of=None):
        """A new pane (kind, on host's name) beside of (a pane; the one with the keys, if none) on side (left, right,
        above, below). Returns it."""
        of = of or self.current or self.chat
        node = {"kind": kind, **({"host": host} if host else {})}
        self._check_new(node)
        made = []
        tile = self._make(node, made)
        self._put_beside(of, tile, side)
        self.focused(tile)
        self._marks()
        self._changed()
        return tile

    def saved(self):
        """The layout as a restart keeps it: each pane by what it is (its chat's id, the chat with the keys marked;
        a terminal's or browser's host), to be opened again (restore)."""
        def kept(node):
            if "pane" in node:
                tile = self.find(node["pane"])
                out = {"kind": tile.kind, **({"host": tile.info["host"]} if tile.info.get("host") else {})}
                if tile.kind == "chat":
                    view = tile.info["view"]
                    out.update({"chat": view.session_id} if view.session_id else {})
                    out.update({"focused": True} if view is self.win.chat else {})
                return out
            axis = "row" if "row" in node else "column"
            return {axis: [kept(c) for c in node[axis]], "sizes": node["sizes"]}
        return kept(self.layout())

    def restore(self, saved):
        """The panes as a restart kept them (saved): the chat with the keys then is this window's chat; the other
        chats opened again where they're still listed (one that isn't: left out)."""
        def opened(node):
            if "kind" in node:
                if node["kind"] == "chat":
                    if node.get("focused"):
                        return {"pane": self.chat.id}
                    if not node.get("chat") or self.win.sidebar.find_info(node["chat"]) is None:
                        return None
                    return {"kind": "chat", "chat": node["chat"]}
                return {"kind": node["kind"], **({"host": node["host"]} if node.get("host") else {})}
            axis = "row" if "row" in node else "column"
            kept = [(o, s) for c, s in zip(node[axis], node.get("sizes") or [1] * len(node[axis]))
                    if (o := opened(c)) is not None]
            if not kept:
                return None
            if len(kept) == 1:
                return kept[0][0]
            return {axis: [o for o, _s in kept], "sizes": [s for _o, s in kept]}
        spec = opened(saved) if isinstance(saved, dict) else None
        if spec is None or "pane" in spec:
            return
        try:
            self.set_layout(spec)
        except ValueError as e:  # (a host gone since, say: the window as it is)
            print(f"tiling: couldn't put the panes back: {e}", file=sys.stderr)

    def end_all(self):
        """Every pane but its chats' ended (its window's closing): terminals stopped, browsers let go of."""
        for t in self.tiles():
            if t.kind != "chat":
                self._ended(t)

    def close(self, tile):
        """A pane closed (not the last chat's): the panes beside it take its room."""
        if tile not in self.tiles() or (tile.kind == "chat" and len(self.chats()) == 1):
            return False
        self.set_layout(prune(self.layout(), tile.id))
        return True

    # ---- making it
    def _check_new(self, node):
        kind = node.get("kind")
        if kind not in KINDS:
            raise ValueError(f"A new pane's kind is chat, terminal or browser, not {kind!r}.")
        if kind == "chat":
            if (ref := node.get("chat")) and self.win.chat_pane(ref) is not None:
                raise ValueError(f"The chat {ref} is open already, in pane {self.win.chat_pane(ref).id}.")
            return
        if node.get("host") is not None:
            self._host(node["host"])

    def _host(self, name):
        """A host's (key, name, Remote) by its name (this machine's, if none)."""
        hosts = list(self.hosts())
        if name is None or str(name).strip() == "":
            key, label = hosts[0]
        else:
            found = next(((k, n) for k, n in hosts if n.lower() == str(name).strip().lower()), None)
            if found is None:
                raise ValueError(f"No host {name!r}: they're {', '.join(n for _k, n in hosts)}.")
            key, label = found
        remote = self.remote(key)
        if remote is False:
            raise ValueError(f"The host {label} isn't reachable now.")
        return key, label, remote

    def _make(self, node, made):
        if node["kind"] == "chat":
            tile = self.chat_tile(self.open_chat(node.get("chat")))
            made.append(tile)
            return tile
        key, label, remote = self._host(node.get("host"))
        holder = [None]
        if node["kind"] == "terminal":
            body = terminal_body(remote, label, lambda: GLib.idle_add(
                lambda: holder[0] is not None and self.close(holder[0]) and False))
            tile = Tile(self, "terminal", body, wording.say("multiplex.terminal_menu"), label, {"host": label},
                        close=lambda t: getattr(t.body, "close_all", lambda: None)())
        else:
            import browserpane
            body = browserpane.BrowserPane(self.win, bound=BrowserHolder(lambda: holder[0]))
            bar = body.chrome.bar  # (Emission's bars, without a window's buttons: the pane's in Baude's window)
            if hasattr(bar, "set_show_end_title_buttons"):
                bar.set_show_end_title_buttons(False)
                bar.set_show_start_title_buttons(False)
            tile = Tile(self, "browser", body, wording.say("bot_browser.title"), label, {"host": label},
                        close=lambda t: (t.body.stop(), widgets.discard(t.body)))
            GLib.idle_add(lambda: body.show({"id": f"browser:{key}", "default": True, "bot": {"name": label},
                                             "remote": remote}) and False)
        holder[0] = tile
        made.append(tile)
        return tile

    def _ended(self, tile):
        if tile.closing is not None:
            tile.closing(tile)
        if tile.get_parent() is not None:
            tile.unparent()

    def _build(self, spec, old, made):
        if "pane" in spec:
            return old[spec["pane"]]
        if "kind" in spec:
            return self._make(spec, made)
        axis = "row" if "row" in spec else "column" if "column" in spec else None
        if axis is None or not isinstance(spec[axis], list) or not spec[axis]:
            raise ValueError("A layout's node is {\"row\": […]}, {\"column\": […]}, {\"pane\": id} or "
                             "{\"kind\": …, \"host\": …}.")
        children = [self._build(c, old, made) for c in spec[axis]]
        if len(children) == 1:
            return children[0]
        sizes = spec.get("sizes") or [1] * len(children)
        if len(sizes) != len(children) or any(not isinstance(s, (int, float)) or s <= 0 for s in sizes):
            raise ValueError("sizes: one positive number for each of the row's or column's panes.")
        return make_split(axis, children, sizes)

    def _detach(self, node):
        """Every pane out of the splits it's in (to be put in again: _build)."""
        if isinstance(node, Gtk.Paned):
            ends = node.get_start_child(), node.get_end_child()
            node.set_start_child(None)
            node.set_end_child(None)
            for child in ends:
                if child is not None:
                    self._detach(child)

    def _put_beside(self, of, tile, side):
        if side not in ("left", "right", "above", "below"):
            raise ValueError("side: left, right, above or below.")
        spec = self.layout()
        new = {"pane": "__new__"}

        def place(node):
            if node.get("pane") == of.id:
                axis = "row" if side in ("left", "right") else "column"
                pair = [new, node] if side in ("left", "above") else [node, new]
                return {axis: pair, "sizes": [1, 1]}
            for axis in ("row", "column"):
                if axis in node:
                    return {**node, axis: [place(c) for c in node[axis]]}
            return node
        placed = place(spec)
        old = {t.id: t for t in self.tiles()}
        old["__new__"] = tile
        self._detach(self.root)
        self.remove(self.root)
        self.root = self._build(placed, old, [])
        self.append(self.root)

    def _changed(self):
        for fn in list(self.listeners):
            fn()


def terminal_body(remote, label, emptied):
    """A pane's terminals (terminalpane.TerminalPane) on remote's host, one open; without VTE, what's missing."""
    import multiplexterm
    if (dep := multiplexterm.missing()) is not None:
        import depsview
        missing = depsview.Missing()
        missing.show(dep, "multiplex.terminal_menu")
        return missing
    import terminalpane
    where = {"via": "local"} if remote is None else remote.where
    pane = terminalpane.TerminalPane(lambda: (where, label), empty=emptied)
    pane.open(where, label)
    return pane


def make_split(axis, children, sizes):
    """children side by side (row) or one over another (column), in a chain of Gtk.Paned, each its share of the
    room by sizes as it's first laid out."""
    orient = Gtk.Orientation.HORIZONTAL if axis == "row" else Gtk.Orientation.VERTICAL
    first, rest = children[0], children[1:]
    end = rest[0] if len(rest) == 1 else make_split(axis, rest, sizes[1:])
    paned = Gtk.Paned(orientation=orient, start_child=first, end_child=end, resize_start_child=True,
                      resize_end_child=True, shrink_start_child=False, shrink_end_child=False, wide_handle=False)
    paned.add_css_class("tile-split")
    paned.axis, paned.chained, paned.share = axis, False, sizes[0] / sum(sizes)
    if len(rest) > 1:
        end.chained = True
    widgets.paned_grip(paned)

    def place(*_):
        size = paned.get_width() if axis == "row" else paned.get_height()
        if size <= 0:
            return True
        paned.set_position(round(size * paned.share))
        paned.placed = True
        return False

    def dragged(*_):  # (its share as it's dragged to, once it's been put where it was asked to be)
        size = paned.get_width() if axis == "row" else paned.get_height()
        if getattr(paned, "placed", False) and size > 0:
            paned.share = min(0.95, max(0.05, paned.get_position() / size))
    paned.add_tick_callback(lambda *_: place())
    paned.connect("notify::position", dragged)
    return paned


def edges(node, left=True, top=True):
    """Each pane set into the frame with one gap between it and the next, the same every way: its start gap only at
    the left edge, its gap under the window's bar only at the top (each pane's end and bottom gaps are the gaps
    between them)."""
    if isinstance(node, Tile):
        node.set_margin_start(widgets.INSIDE_GAP if left else 0)
        (node.add_css_class if top else node.remove_css_class)("baude-under-bar")
        return
    start, end = node.get_start_child(), node.get_end_child()
    if node.axis == "row":
        edges(start, left, top)
        edges(end, False, top)
    else:
        edges(start, left, top)
        edges(end, left, False)


def split_children(node):
    if not isinstance(node, Gtk.Paned):
        return []
    return [c for c in (node.get_start_child(), node.get_end_child()) if c is not None]


def node_spec(node):
    if isinstance(node, Tile):
        return node.spec()
    axis = node.axis
    children, sizes, chain = [], [], []
    while True:
        start, end = node.get_start_child(), node.get_end_child()
        chain.append(node)
        children.append(start)
        if isinstance(end, Gtk.Paned) and getattr(end, "chained", False) and end.axis == axis:
            node = end
            continue
        children.append(end)
        break
    left = 1.0  # (each pane's share, as asked or as its gap was dragged since: Gtk.Paned's own sizes are 0 till
    for paned in chain:  # it's laid out)
        sizes.append(round(1000 * left * paned.share))
        left -= left * paned.share
    sizes.append(round(1000 * left))
    return {axis: [node_spec(c) for c in children], "sizes": [max(1, s) for s in sizes]}


def free(widget):
    """widget out of whatever it's in (a split, a box)."""
    parent = widget.get_parent()
    if isinstance(parent, Gtk.Paned):
        if parent.get_start_child() is widget:
            parent.set_start_child(None)
        else:
            parent.set_end_child(None)
    elif parent is not None:
        parent.remove(widget)


def check_node(node):
    """A layout's node as set_layout takes it (see the module), or ValueError saying what's wrong."""
    if not isinstance(node, dict):
        raise ValueError("A layout's node is an object: a row, a column or a pane.")
    axis = "row" if "row" in node else "column" if "column" in node else None
    if axis is None:
        if "pane" not in node and "kind" not in node:
            raise ValueError("A layout's node is {\"row\": […]}, {\"column\": […]}, {\"pane\": id} or "
                             "{\"kind\": …, \"host\": …}.")
        return
    children = node[axis]
    if not isinstance(children, list) or not children:
        raise ValueError(f"A {axis} needs one pane or more.")
    sizes = node.get("sizes")
    if sizes is not None and (not isinstance(sizes, list) or len(sizes) != len(children) or
                              any(not isinstance(s, (int, float)) or isinstance(s, bool) or s <= 0 for s in sizes)):
        raise ValueError(f"sizes: one positive number for each of the {axis}'s {len(children)} panes.")


def revive_ids(spec):
    """A layout as layout() gives it, as set_layout takes it: each pane by its id alone."""
    if "pane" in spec:
        return {"pane": spec["pane"]}
    axis = "row" if "row" in spec else "column"
    return {axis: [revive_ids(c) for c in spec[axis]], "sizes": spec["sizes"]}


def walk_spec(spec):
    yield spec
    for axis in ("row", "column"):
        for child in spec.get(axis) or ():
            yield from walk_spec(child)


def prune(spec, pid):
    """spec without the pane pid (a row or column left with one pane: that pane)."""
    for axis in ("row", "column"):
        if axis in spec:
            kept = [(prune(c, pid), s) for c, s in zip(spec[axis], spec.get("sizes") or [1] * len(spec[axis]))
                    if c.get("pane") != pid]
            if len(kept) == 1:
                return kept[0][0]
            return {axis: [c for c, _s in kept], "sizes": [s for _c, s in kept]}
    return spec
