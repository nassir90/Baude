"""metashell — Meta shell (BaudeInternal#574): Meta asked from a one-line minibuffer under the main area, as Emacs asks
in its own. Ctrl+/ (widgets.SHELL_KEY) brings Meta's own box (its @ list, its model) down into it. Asked, what was
asked stays there, greyed, a bar along the top running while Meta works; then either the shell goes (Meta acted: what
it did is in the window, and undone in Meta's page or with undo asked here), or the form Meta brought up is over the
box, to fill or to change by asking again, or (Meta only answered) its answer in a line over the box. Esc, or Ctrl+/
again, puts the box (and any form) back in Meta's page and the keys back where they were. Nothing of Meta's is made
twice: the shell holds Meta's one box, and its forms' one card each, for a while."""
import gi

gi.require_version("Gtk", "4.0")
from gi.repository import Gdk, GLib, Gtk, Pango  # noqa: E402

import widgets  # noqa: E402

PULSE_MS = 80


class MetaShell(Gtk.Box):
    """The minibuffer (see the module), under win's main area, as wide as it."""

    def __init__(self, win):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, visible=False, vexpand=False, focusable=True)
        self.win, self.pulse, self.back_to, self.held, self.before = win, None, None, [], None
        self.closing = None  # (the close after a form held is done: _watch_forms)
        self.add_css_class("meta-shell")
        self.bar = Gtk.ProgressBar(visible=False, can_target=False)
        self.bar.add_css_class("meta-shell-bar")
        self.append(self.bar)
        self.forms = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6, visible=False,
                             margin_start=8, margin_end=8, margin_top=8)
        self.forms.add_css_class("meta-ui")
        self.append(self.forms)
        self.echo = Gtk.Label(xalign=0, wrap=True, lines=3, ellipsize=Pango.EllipsizeMode.END, visible=False,
                              margin_start=14, margin_end=14, margin_top=8, selectable=True)
        self.append(self.echo)
        line = Gtk.Box(spacing=8, margin_start=12, margin_end=6, margin_top=6, margin_bottom=6)
        prompt = Gtk.Label(label=meta_name())  # (whose box it is, as Emacs names what its minibuffer asks)
        prompt.add_css_class("meta-shell-prompt")
        line.append(prompt)
        self.asked = Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END, visible=False, hexpand=True,
                               margin_top=5, margin_bottom=5)
        self.asked.add_css_class("dim-label")
        line.append(self.asked)
        self.stop = Gtk.Button(icon_name="media-playback-stop-symbolic", visible=False,
                               tooltip_text=stop_tip())  # (the turn stopped, as the box's own stop button does)
        self.stop.add_css_class("flat")
        self.stop.connect("clicked", lambda *_: self._stop())
        line.append(self.stop)
        self.slot = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, hexpand=True)
        line.append(self.slot)
        self.append(line)
        widgets.inside(self)
        keys = Gtk.EventControllerKey()  # (Esc the box, its @ list and the form didn't take)
        keys.connect("key-pressed", self._key)
        self.add_controller(keys)

    @property
    def meta(self):
        return self.win.panel.meta

    def shown(self):
        return self.get_visible() and self.meta.writing.get_parent() is self.slot

    def toggle(self):
        if self.shown():
            self.close()
        else:
            self.open()

    def open(self):
        """Meta's box down here, the focus in it; Meta's page already shown: its box focused there."""
        win, meta = self.win, self.meta
        if win.main_stack.get_visible_child_name() == "meta":
            meta.composer.grab_focus()
            return
        focus = win.get_focus()
        self.back_to = focus if focus is not None and not focus.is_ancestor(meta) else None
        meta.writing.get_parent().remove(meta.writing)
        self.slot.append(meta.writing)
        meta.busy_listeners.append(self._busy)
        if self.closing is not None:
            GLib.source_remove(self.closing)
            self.closing = None
        self.echo.set_visible(False)
        self.set_visible(True)
        self._busy(meta.ask is not None)
        meta.composer.grab_focus()

    def close(self):
        """Meta's box (and the form held) back in Meta's page, the keys back where they were."""
        if not self.shown():
            return
        self.put_back()
        target = self.back_to if self.back_to is not None and self.back_to.get_root() is self.win else None
        (target or self.win.input).grab_focus()

    def put_back(self):
        meta = self.meta
        if meta.writing.get_parent() is not self.slot:
            return
        if self._busy in meta.busy_listeners:
            meta.busy_listeners.remove(self._busy)
        self._pulse(False)
        self._release()
        self.slot.remove(meta.writing)
        self.slot.set_visible(True)
        meta.changes_box.get_parent().insert_child_after(meta.writing, meta.changes_box)
        self.asked.set_visible(False)
        self.echo.set_visible(False)
        self.set_visible(False)

    # ---- a turn
    def _busy(self, busy):
        meta = self.meta
        self._pulse(busy)
        if busy:
            asked = next((m.get("text") or "" for m in reversed(meta.messages()) if m.get("role") == "user"), "")
            self.asked.set_label(" ".join(asked.split()))
            self.before = (set(meta.forms_open), {a["id"] for a in meta.actions()})
            self._release()
            self.echo.set_visible(False)
        self.asked.set_visible(busy)
        self.stop.set_visible(busy)
        self.slot.set_visible(not busy)
        if busy:
            self.grab_focus()  # (the box hidden: Esc still the shell's)
        if busy or self.before is None:
            return
        GLib.idle_add(self._turn_ended)  # (once the reply's kept: Meta keeps it after it says it's done)

    def _turn_ended(self):
        meta = self.meta
        if self.before is None or not self.shown():
            self.before = None
            return False
        forms_before, actions_before = self.before
        self.before = None
        new = [e for fid, e in meta.forms_open.items() if fid not in forms_before and e.get("form") is not None
               and e["spec"].get("state", "open") == "open"]
        if new:
            self._hold(new)
            meta.composer.grab_focus()
        elif any(a["id"] not in actions_before for a in meta.actions()):
            GLib.idle_add(lambda: self.close() and False)
        else:
            reply = meta.messages()[-1] if meta.messages() else {}
            text = reply.get("text") or "" if reply.get("role") == "meta" else ""
            self.echo.set_label(" ".join(text.split()))
            self.echo.set_visible(bool(text))
            meta.composer.grab_focus()
        return False

    def _stop(self):
        if (ask := self.meta.ask) is not None:
            ask.stop()

    def _hold(self, entries):
        """The forms Meta brought up, over the box (their cards out of their replies till they're done or put back)."""
        for e in entries:
            widget = e["widget"]
            if (parent := widget.get_parent()) is not None:
                parent.remove(widget)
            widget.held_elsewhere = True
            widget.remove_css_class("meta-pinned")
            self.forms.append(widget)
            self.held.append(e)
        self.forms.set_visible(bool(self.held))
        self.add_tick_callback(self._watch_forms)

    def _watch_forms(self, *_):
        """A form held submitted or cancelled: the shell's done."""
        if not self.held:
            return False
        if all(e["spec"].get("state", "open") != "open" for e in self.held):
            def done():
                self.closing = None
                self.close()
                return False
            self.closing = GLib.timeout_add(600, done)  # (what came of it seen a moment)
            return False
        return True

    def _release(self):
        for e in self.held:
            widget, slot = e["widget"], e.get("slot")
            widget.held_elsewhere = False
            if widget.get_parent() is self.forms:
                self.forms.remove(widget)
            if slot is not None and slot.get_root() is not None:
                slot.set_size_request(-1, -1)
                slot.append(widget)
        self.held = []
        self.forms.set_visible(False)

    def _pulse(self, on):
        self.bar.set_visible(on)
        if on and self.pulse is None:
            self.pulse = GLib.timeout_add(PULSE_MS, lambda: self.bar.pulse() or True)
        elif not on and self.pulse is not None:
            GLib.source_remove(self.pulse)
            self.pulse = None

    def _key(self, _c, keyval, _code, state):
        if keyval == Gdk.KEY_Escape and not state & (Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.ALT_MASK):
            if self.meta.ask is not None:  # (Meta at work: stopped, as Emacs's C-g stops what it's doing)
                self._stop()
            else:
                self.close()
            return True
        return False


def stop_tip():
    from baudelib import wording
    return wording.say("common.stop")


def meta_name():
    import meta
    return meta.NAME
