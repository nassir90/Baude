"""themescene — a theme package's scene behind a desktop window (Baude's, Record's, Multiplex's and Emission's: hook,
window): a Gtk.GLArea under everything in the window's top overlay (scenerender draws it), the window's frame,
sidebar and inside made see-through over it where the skin says (themeskin), presents for the sidebar's chats under
the tree: a click on one (where nothing of the window's own is) opens its chat, a drag pulls it about on its string.

It draws only while its window is shown, in front and not minimised: paused otherwise, its last frame kept. At rest
30 frames a second, 60 while a present's held or falling; with animations off (GTK's gtk-enable-animations), a still
frame, drawn again only when something changes. The shot follows what the window shows: home while the chat's empty
(its inside left clear, a stage for the tree), chat once it has something in it (the inside on glass), inbox while
the Inbox is open; framed in the chat's area, not behind the sidebar.

With no package picked, or one without a scene, none of this is made: no GLArea, no GL, no ticks (attach() and
detach() are called by themelook as the theme changes, and by a window made while one's drawn)."""
import sys
import time
import weakref

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gdk, GLib, Gtk  # noqa: E402

REST_FPS, ACTIVE_FPS = 30, 60
SLOW_S = 0.06  # (a frame taking longer than this, five in a row: a still frame instead)
SHOTS = ("home", "chat", "inbox")  # (the window's class says which: scene-home, scene-chat, scene-inbox)
EMPTY = (Gtk.Box, Gtk.ScrolledWindow, Gtk.Viewport, Gtk.Overlay, Gtk.Stack, Adw.Clamp, Adw.ClampScrollable,
         Adw.ToolbarView, Gtk.Paned, Gtk.Revealer, Adw.ToastOverlay, Gtk.GLArea, Gtk.ListBox, Gtk.CenterBox,
         Adw.ViewStack)  # (what a click can land on that's nothing of its own: the scene gets it there)


def apply(pkg):
    """The package shown (None: none) drawn behind every window that can have one (its scene_hooks: the top
    Gtk.Overlay the scene goes under, host; stage(), the widget whose area the shot's framed in; items(), the chats
    for the presents, [(key, label)]; open(key), a chat opened; shot(), home, chat or inbox)."""
    for win in [w for w in Gtk.Window.list_toplevels() if getattr(w, "scene_hooks", None) is not None]:
        if pkg is not None and pkg.scene:
            attach(win, pkg)
        else:
            detach(win)


def hook(win, hooks):
    """win one that can have a scene behind it (hooks: its scene_hooks, as apply has them), drawn there now if the theme
    drawn has one (Baude's window, Record's, a window()'s)."""
    win.scene_hooks = hooks
    look = sys.modules.get("themelook")
    if look is not None and (pkg := look.package()) is not None and pkg.scene:
        attach(win, pkg)


def window(win, frame, inside):
    """A window of one inside under its bar (Multiplex's, Emission's): frame (its .baude-frame, the bar on it, inside
    set into it) put in the Gtk.Overlay a theme's scene goes under, which is returned, for the window's content. Its
    frame and bar see-through over the scene, as Baude's and Record's are; the inside (a terminal, a web page) opaque
    over it, as Meta's is in Baude (widgets.over_scene)."""
    import widgets
    host = Gtk.Overlay(child=frame)
    widgets.over_scene(inside)
    hook(win, {"host": host, "stage": lambda: inside, "items": None, "open": None, "shot": lambda: "chat"})
    return host


def attach(win, pkg):
    b = getattr(win, "scene_backdrop", None)
    if b is not None and b.pkg is pkg:
        return
    detach(win)
    b = win.scene_backdrop = Backdrop(win, pkg)
    host = win.scene_hooks["host"]
    host.add_overlay(b)
    b.insert_before(host, host.get_child())  # (first of the overlay's children: drawn under the rest, picked last)
    win.add_css_class("scene-on")
    b.watch()


def detach(win):
    b = getattr(win, "scene_backdrop", None)
    if b is None:
        return
    win.scene_backdrop = None
    for c in ("scene-on",) + tuple(f"scene-{n}" for n in SHOTS):
        win.remove_css_class(c)
    b.unwatch()
    win.scene_hooks["host"].remove_overlay(b)


def refresh_items(win):
    """The window's chats changed (its sidebar filled again): its presents follow."""
    b = getattr(win, "scene_backdrop", None)
    if b is not None:
        b.items_changed()


class Backdrop(Gtk.GLArea):
    def __init__(self, win, pkg):
        super().__init__(hexpand=True, vexpand=True, can_target=False, can_focus=False, auto_render=False)
        import scenerender
        self.win, self.pkg = weakref.proxy(win), pkg
        self.set_required_version(3, 3)
        self.set_has_depth_buffer(False)
        self.scene = scenerender.Scene(pkg, on_tap=self._tapped)
        self.tick_id, self.last, self.handlers, self.timer = None, None, [], None
        self.drawn_at, self.checked = 0.0, 0.0
        self.slow, self.took = False, []
        self.hovered = None  # (the present the pointer's on: it hopped as the pointer came)  # (frames too slow to move: _render's, timed with what GL blocks on)
        self.failed = False
        self.connect("realize", self._realize)
        self.connect("unrealize", self._unrealize)
        self.connect("render", self._render)
        self.connect("map", lambda *_: self._wake())
        self.connect("unmap", lambda *_: self._sleep())

    # ---- what the window says

    def watch(self):
        win, hooks = self.win, self.win.scene_hooks
        for obj, sig in ((win, "notify::is-active"), (win, "notify::visible"),
                         (Gtk.Settings.get_default(), "notify::gtk-enable-animations")) + \
                ((win, "notify::suspended"),) * (win.find_property("suspended") is not None):
            self.handlers.append((obj, obj.connect(sig, lambda *_: self._wake())))
        host = hooks["host"]
        drag = Gtk.GestureDrag(button=Gdk.BUTTON_PRIMARY, propagation_phase=Gtk.PropagationPhase.CAPTURE)
        drag.connect("drag-begin", self._press)
        drag.connect("drag-update", self._drag)
        drag.connect("drag-end", lambda *_: self._release(False))
        drag.connect("cancel", lambda *_: self._release(True))
        motion = Gtk.EventControllerMotion()
        motion.connect("motion", self._hover)
        motion.connect("leave", lambda *_: host.set_cursor(None))
        self.controllers = [drag, motion]
        for c in self.controllers:
            host.add_controller(c)
        # (what the window shows, looked at a few times a second, paused or not: the shot, the stage, the inside's
        # glass. A still frame's drawn when it changes)
        self.timer = GLib.timeout_add(300, self._look)
        self.items_changed()

    def unwatch(self):
        for obj, h in self.handlers:
            obj.disconnect(h)
        self.handlers = []
        host = self.win.scene_hooks["host"]
        for c in getattr(self, "controllers", []):
            host.remove_controller(c)
        if self.timer is not None:
            GLib.source_remove(self.timer)
            self.timer = None
        host.set_cursor(None)
        self._sleep()

    def items_changed(self):
        items = self.win.scene_hooks.get("items")
        if items is not None:
            slots = (self.pkg.scene or {}).get("slots") or [None]
            self.scene.set_items(items(slots[0]))
            self._kick()

    def _tapped(self, key):
        opener = self.win.scene_hooks.get("open")
        if opener is not None:
            GLib.idle_add(lambda: (opener(key), False)[1])

    # ---- running

    def _running(self):
        try:
            win = self.win
            suspended = win.find_property("suspended") is not None and win.get_property("suspended")  # (GTK 4.12+)
            return self.get_mapped() and win.get_visible() and win.is_active() and not suspended and not self.failed
        except ReferenceError:
            return False

    def _still(self):
        """A still frame, drawn again only when something changes: with animations off, and where frames come too
        slowly to move (GL drawn by the CPU, or frames of over SLOW_S each)."""
        return (not Gtk.Settings.get_default().get_property("gtk-enable-animations") or self.scene.software
                or self.slow)

    def _wake(self):
        self.scene.still = self._still()
        if self._running() and self.tick_id is None:
            self.last = None
            self.scene.drawn_frames = 0
            self.tick_id = self.add_tick_callback(self._tick)
        elif not self._running():
            self._sleep()
        self.queue_render()

    def _sleep(self):
        if self.tick_id is not None:
            self.remove_tick_callback(self.tick_id)
            self.tick_id = None

    def _kick(self):
        """Something changed (a present, the shot): drawn again, still or paused."""
        self.scene.drawn_frames = 0
        if self.tick_id is None and self._running():
            self._wake()
        self.queue_render()

    def _tick(self, _w, clock):
        now = clock.get_frame_time() / 1e6
        # (moving: a present held, or falling; while still, only one held, as the rest are settled at once)
        active = self.scene.held is not None or not self.scene.still and self.scene.busy()
        if self.scene.still and not active and self.scene.drawn_frames >= 3:
            self.tick_id = None
            return GLib.SOURCE_REMOVE
        if now - self.drawn_at >= 1 / (ACTIVE_FPS if active else REST_FPS) - 0.004:
            self.drawn_at = now
            self.queue_render()
        return GLib.SOURCE_CONTINUE

    def _look(self):
        try:
            if self.win.get_visible() and self._follow():
                self._kick()
        except ReferenceError:
            self.timer = None
            return GLib.SOURCE_REMOVE
        return GLib.SOURCE_CONTINUE

    def _follow(self):
        """The shot and the stage, as the window shows now: whether they changed."""
        hooks = self.win.scene_hooks
        was = (self.scene.shot, self.scene.stage)
        shot = hooks["shot"]() if hooks.get("shot") else "home"
        self.scene.shot = shot
        for name in SHOTS if not self.failed else ():
            (self.win.add_css_class if name == shot else self.win.remove_css_class)(f"scene-{name}")
        stage = hooks["stage"]() if hooks.get("stage") else None
        rect = None
        if stage is not None and stage.get_mapped():
            ok, b = stage.compute_bounds(self)
            if ok and b.size.width > 40 and b.size.height > 40:
                rect = (b.origin.x, b.origin.y, b.size.width, b.size.height)
        self.scene.stage = rect
        frost = []
        for widget, radius in (hooks["glass"](shot, not self.pane_clear()) if hooks.get("glass") else ()):
            if widget is not None and widget.get_mapped():
                ok, b = widget.compute_bounds(self)
                if ok and b.size.width > 4 and b.size.height > 4:
                    if radius is None:
                        radius = ((self.pkg.skin or {}).get("glass") or {}).get("radius", 14)
                    frost.append((b.origin.x, b.origin.y, b.size.width, b.size.height, float(radius)))
        changed = (self.scene.shot, self.scene.stage, self.scene.frost) != was + (frost,)
        self.scene.frost = frost
        return changed

    def _realize(self, area):
        area.make_current()
        self.took = []
        if area.get_error() is not None:
            self._failed(area.get_error().message)
            return
        t0 = time.perf_counter()
        if not self.scene.realize():
            self._failed(self.scene.error)
            return
        self._follow()
        GLib.idle_add(lambda: (self._wake(), False)[1])  # (still, or not, now its GL's known: software's still)
        print(f"baude: {self.pkg.name}'s scene loaded in {(time.perf_counter() - t0) * 1000:.0f} ms", file=sys.stderr)

    def _failed(self, why):
        """No scene after all (no GL, or a package that can't be drawn): the window drawn as it is without one (its
        own backgrounds, not see-through), and a toast saying why."""
        self.failed = True
        for c in ("scene-on",) + tuple(f"scene-{n}" for n in SHOTS):
            self.win.remove_css_class(c)
        import themelook
        themelook.scene_failed(self.pkg.name, why)

    def _unrealize(self, area):
        area.make_current()
        if area.get_error() is None:
            self.scene.release()

    def _render(self, area, _ctx):
        if self.failed or not self.scene.ready:
            return False
        import scenegl
        fbo = scenegl.integer(self.scene.gl, scenegl.FRAMEBUFFER_BINDING)  # (GTK's, before a resize binds the scene's)
        s = area.get_scale_factor()
        w, h = area.get_width(), area.get_height()
        self.scene.resize(w, h, w * s, h * s)
        now = time.monotonic()
        dt = 0.0 if self.last is None else now - self.last
        self.last = now
        self.scene.settle = self.tick_id is None
        t0 = time.perf_counter()
        try:
            self.scene.frame(fbo, dt)
        except Exception as e:  # noqa: BLE001 (a hook that won't compile, say: said once, the scene taken away)
            import traceback
            traceback.print_exc()
            self._failed(str(e) or type(e).__name__)
            return False
        if not self.scene.still:  # (moving: a few frames that each took too long, and it's still from then on)
            self.took = (self.took + [time.perf_counter() - t0])[-5:]
            if len(self.took) == 5 and min(self.took) > SLOW_S:
                self.slow = True
                print(f"baude: {self.pkg.name}'s scene draws a still frame here (frames of "
                      f"{sum(self.took) / 5 * 1000:.0f} ms)", file=sys.stderr)
                GLib.idle_add(lambda: (self._wake(), False)[1])
        return True

    # ---- the pointer: a present where nothing of the window's own is, the scene's

    def pane_clear(self):
        """Whether the skin leaves a full-screen pane clear (glass.pane 0): else it's frosted, the scene behind it."""
        import themeskin
        return themeskin.pane_tint(self.pkg.skin) <= 0

    def _empty_at(self, x, y):
        """Whether (x, y) is on nothing of the window's own, and on the scene where it's clear (not behind the
        inside's glass)."""
        if self.scene.shot != "home" and not (self.scene.shot == "inbox" and self.pane_clear()):
            return False
        host = self.win.scene_hooks["host"]
        picked = host.pick(x, y, Gtk.PickFlags.DEFAULT)
        return picked is None or type(picked) in EMPTY or picked is host

    def _hover(self, _c, x, y):
        host = self.win.scene_hooks["host"]
        key = self.scene.present_at(x, y)
        on = key is not None and self._empty_at(x, y)
        host.set_cursor(Gdk.Cursor.new_from_name("pointer") if on else None)
        # (a present the pointer comes to hops, once each time it comes: the scene answers it)
        if on and key != self.hovered and self.scene.held is None and self.scene.hop(key):
            self._kick()
        self.hovered = key if on else None

    def _press(self, gesture, x, y):
        if self.scene.present_at(x, y) is None or not self._empty_at(x, y) or not self.scene.press(x, y):
            gesture.set_state(Gtk.EventSequenceState.DENIED)
            return
        gesture.set_state(Gtk.EventSequenceState.CLAIMED)
        self.start = (x, y)
        self._kick()

    def _drag(self, _gesture, dx, dy):
        if self.scene.held is not None:
            self.scene.drag(self.start[0] + dx, self.start[1] + dy)
            self._kick()

    def _release(self, cancel):
        if self.scene.held is not None:
            self.scene.release_press(cancel)
            self._kick()
