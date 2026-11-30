"""The strip that counts changes and keeps their controls together."""
import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, GLib, Gtk, Pango  # noqa: E402

from baudelib import tokens, wording  # noqa: E402


def bar(style):
    box = Gtk.Box(spacing=2, visible=False, css_classes=[style])
    label = Gtk.Label(xalign=0, hexpand=True, valign=Gtk.Align.CENTER, css_classes=["caption"],
                      ellipsize=Pango.EllipsizeMode.END)
    box.append(label)
    return box, label


def button(box, run, *, text=None, icon=None, tip=None, styles=("flat",)):
    b = Gtk.Button(tooltip_text=tip, valign=Gtk.Align.CENTER, css_classes=styles,
                   **({"label": text} if text is not None else {"icon_name": icon}))
    b.connect("clicked", lambda *_: run())
    box.append(b)
    return b


CSS = tokens.css("""
.docs-review { background: alpha(currentColor, {diff.dock-alpha}); padding: 4px 8px 4px 12px; }
.docs-review button { min-height: 26px; padding: 0 8px; }
.docs-review button.suggested-action { padding: 0 12px; }
.docs-review .docs-review-hold { border-radius: 6px; }
.docs-review .docs-review-hold button { border-radius: 6px; }
""")
HOLD_US = int(tokens.number("diff.hold-ms") * 1000)
_css = None


class HoldAction(Gtk.Overlay):
    """Tap to decide the current change. Hold until the fill completes to decide the whole page."""

    def __init__(self, text, tip, act, holding):
        super().__init__(valign=Gtk.Align.CENTER, overflow=Gtk.Overflow.HIDDEN, css_classes=["docs-review-hold"])
        self.act, self.holding = act, holding
        self.start, self.timer, self.fill = None, 0, 0.0
        self.button = Gtk.Button(label=text, tooltip_text=tip, css_classes=["suggested-action"])
        self.button.connect("clicked", lambda *_: act(False))
        self.set_child(self.button)
        self.progress = Gtk.DrawingArea(can_target=False)
        self.progress.set_draw_func(self._draw_fill)
        self.add_overlay(self.progress)
        click = Gtk.GestureClick(button=Gdk.BUTTON_PRIMARY, propagation_phase=Gtk.PropagationPhase.CAPTURE)
        click.connect("pressed", self._press)
        click.connect("released", self._release)
        click.connect("cancel", lambda *_: self.cancel())
        self.add_controller(click)
        motion = Gtk.EventControllerMotion()
        motion.connect("leave", lambda *_: self.cancel())
        self.add_controller(motion)
        self.connect("unmap", lambda *_: self.cancel())

    def _draw_fill(self, _area, cr, width, height):
        if self.fill:
            cr.set_source_rgba(1, 1, 1, 0.32)
            cr.rectangle(0, 0, width * self.fill, height)
            cr.fill()

    def _press(self, gesture, _n, _x, _y):
        gesture.set_state(Gtk.EventSequenceState.CLAIMED)
        self.cancel()
        self.start = GLib.get_monotonic_time()
        self.timer = GLib.timeout_add(16, self._tick)

    def _tick(self):
        self.fill = min(1, (GLib.get_monotonic_time() - self.start) / HOLD_US)
        self.holding(self.fill if self.fill < 1 else 0)
        self.progress.queue_draw()
        if self.fill < 1:
            return GLib.SOURCE_CONTINUE
        self.timer = 0
        self.cancel()
        self.act(True)
        return GLib.SOURCE_REMOVE

    def _release(self, _gesture, _n, x, y):
        short = self.start is not None
        self.cancel()
        if short and 0 <= x < self.get_width() and 0 <= y < self.get_height():
            self.act(False)

    def cancel(self):
        if self.timer:
            GLib.source_remove(self.timer)
        if self.fill:
            self.holding(0)
        self.start, self.timer, self.fill = None, 0, 0
        self.progress.queue_draw()


class DocsBar:
    def __init__(self, step, decide):
        global _css
        if _css is None:
            import theming
            display = Gdk.Display.get_default()
            _css = Gtk.CssProvider()
            _css.load_from_string(CSS)
            Gtk.StyleContext.add_provider_for_display(display, _css, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION)
            theming.rounded_css(display, CSS)
        self.box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=4, visible=False, css_classes=["docs-review"])
        self.top, self.label = bar("docs-review-top")
        self.top.set_visible(True)
        self.box.append(self.top)
        self.action_row = Gtk.Box(spacing=4)
        self.top.append(self.action_row)
        self.n, self.index, self.status = 0, 0, None
        self.arrows = [
            button(self.top, lambda: step(-1), icon="go-up-symbolic", tip=wording.say("bot_memory.previous_change")),
            button(self.top, lambda: step(1), icon="go-down-symbolic", tip=wording.say("bot_memory.next_change")),
        ]
        self.top.reorder_child_after(self.action_row, self.arrows[-1])
        self.actions = []
        for accept in (True, False):
            name = "accept" if accept else "reject"
            action = HoldAction(wording.say(f"bot_memory.{name}"), wording.say(f"bot_memory.{name}_visible"),
                                lambda all_, accept=accept: decide(accept, all_),
                                lambda at, name=name: self._holding(name, at))
            self.actions.append(action)
            self.action_row.append(action)

    def compact(self, on):
        parent = self.action_row.get_parent()
        target = self.box if on else self.top
        if parent != target:
            parent.remove(self.action_row)
            target.append(self.action_row)

    def _holding(self, name, at):
        self.label.set_label(wording.say(f"bot_memory.{name}_holding", n=self.n) if at else self._text())

    def _text(self):
        return self.status or wording.say("bot_memory.changes_position", n=self.n, index=self.index + 1)

    def update(self, n=0, index=0, status=None, enabled=True):
        self.n, self.index, self.status = n, index, status
        self.box.set_visible(n > 0)
        self.box.set_sensitive(enabled)
        self.label.set_label(self._text())
        self.label.set_tooltip_text(self._text())
        for arrow in self.arrows:
            arrow.set_sensitive(n > 1)
        for action in self.actions:
            action.cancel()
