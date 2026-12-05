"""chatview — a chat as Baude's window shows it (BaudeInternal#574): its conversation and what's waiting under it, the
box it's written in, the status line, its banner and find bar, and its tabs (the chat pinned first, code opened from
it after). A window holds it in a pane of its main area (tiling.Tiles).

What the chat does and the rest of its state are still the window's (WindowView, WindowProc, WindowDrafts,
WindowSignal, WindowRemote), which reaches these widgets as its own: CHAT, the names BaudeWindow forwards to its
chat (forward_chat)."""
import collections
import time

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, Gtk, Pango  # noqa: E402

import chatfind  # noqa: E402
import chatparts  # noqa: E402
import composerview  # noqa: E402
import livefeed  # noqa: E402
import panels  # noqa: E402
import widgets  # noqa: E402
from baudelib import tokens, wording  # noqa: E402
from chatinput import AttachTray, ChatRefCompleter, SlashCompleter  # noqa: E402
from composerview import Composer  # noqa: E402
from imageviews import Fade  # noqa: E402
from sessionlist import THIS_MACHINE  # noqa: E402


class ChatView(Gtk.Box):
    """A chat's column (see the module), win's: the window it's in."""

    def __init__(self, win):
        super().__init__(orientation=Gtk.Orientation.VERTICAL)
        self.win = win
        win.chat = self  # (its widgets the window's to reach as they're made: forward_chat)
        # transcript
        chat_h, chat_v = tokens.px("gap.chat-h"), tokens.px("gap.chat-v")
        self.transcript = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10,
                                  margin_top=chat_v, margin_bottom=chat_v, margin_start=chat_h, margin_end=chat_h)
        self.transcript.add_css_class("zoomable")
        # (messages written while the agent works, not sent yet, under the conversation: queue_message)
        self.queue_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10, visible=False,
                                 margin_bottom=chat_v, margin_start=chat_h, margin_end=chat_h)
        self.queue_box.add_css_class("zoomable")
        self.queued, self.queue_upto = [], None  # (QueuedTurns, oldest first; the last to send once the turn's ended)
        column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        column.append(self.transcript)
        column.append(self.queue_box)
        over = Gtk.Overlay(child=column)
        self.clamp = Adw.Clamp(child=over)
        # (at its natural height, its code blocks at most 2/3 of it: panels.markdown_scroller, Record's Read's too)
        self.scroller = panels.markdown_scroller(self.clamp, vexpand=True)
        self.text_selection = chatfind.ChatSelection(self.transcript, self.scroller, over)  # (Record's Read's too)
        win.apply_full_width(bool(win.settings.get("full_width")))
        self.follow = livefeed.FollowEnd(self.scroller)  # (the newest in view, once it's read to: on_layout)
        self.restore_scroll = None  # (distance from the bottom, until) after a restart
        self.toggle_held = self.slack = None  # (a toggle clicked in the chat, till it's done sliding: hold_toggle)
        vadj = self.scroller.get_vadjustment()
        vadj.connect("value-changed", win.on_scrolled)
        wheel = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.VERTICAL)
        wheel.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        wheel.connect("scroll", win.on_reader_scroll)
        self.scroller.add_controller(wheel)
        # (its own scrolling and glide, each a step from where the view is: GTK's glide undid the view's moving by a
        # chunk of history drawn above it, mid-glide)
        self.scroll_glide = panels.ScrollGlide(self.scroller, lambda: bool(win.history and win.history.more),
                                                rested=win.chat_still, moved=win.reader_moved)
        # (the reader's other ways of moving it, as against GTK clamping it, the view held, or the end followed: the
        # scrollbar while it's held, the keys while they're pressed and a moment after, as GTK eases to where they go)
        self.thumb_held, self.keyed_at = False, 0.0
        thumb = Gtk.EventControllerLegacy(propagation_phase=Gtk.PropagationPhase.CAPTURE)
        thumb.connect("event", win.on_scrollbar_event)
        self.scroller.get_vscrollbar().add_controller(thumb)
        keys = Gtk.EventControllerKey(propagation_phase=Gtk.PropagationPhase.CAPTURE)
        keys.connect("key-pressed", lambda *_: setattr(self, "keyed_at", time.monotonic()) or False)
        self.scroller.add_controller(keys)
        self.connect("realize", lambda *_: (self.get_frame_clock().connect_after("layout", win.on_layout),
                                             self.get_frame_clock().connect_after("layout", win.place_earlier_spin)))
        # (while it's scrolled: see reader_moved; the earlier chunks drawn a little a frame: see fill_frame)
        self.moved_at, self.still_timer, self.cull_at = 0.0, None, None
        self.fill_jobs, self.fill_tick, self.fill_reveal, self.estimate_tick = collections.deque(), None, 1, None
        self.fill_held, self.looked_in = None, (None, set())  # (load_history; find_beyond)
        self.fill_sweeping, self.above_changed, self.place_at = False, False, None

        # composer (composerview.Composer: Record's too)
        self.attach_btn = Gtk.Button(icon_name="list-add-symbolic",
                                     tooltip_text=wording.say("attachments.attach_tip"))
        self.attach_btn.add_css_class("flat")
        self.attach_btn.connect("clicked", win.on_pick_attachments)
        box_overlay = self.composer_box = Composer(
            buttons=[self.attach_btn],
            send_tip=f"Send ({composerview.SEND_KEY})\nNew line: Enter\n"
                     "@: a chat, a file, a pull request…")
        self.input, self.composer_md, self.send_btn = box_overlay.input, box_overlay.markdown, box_overlay.send
        self.input.get_buffer().connect("changed", lambda *_: win.draft_changed())
        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", win.on_key)
        self.input.add_controller(keys)
        self.input.connect("paste-clipboard", win.on_paste)  # (⌘V, Ctrl+V, Shift+Insert, the menu's Paste)
        self.send_btn.connect("clicked", lambda *_: win.interrupt() if win.busy else win.on_send())
        # (the stop button, at a turn: stops it, a revert pending or not; Enter queues what's written: on_send)
        # (what's attached to it: chatinput.AttachTray's, as the Inbox's reply box has, BaudeInternal#546)
        self.tray = AttachTray(self.input, changed=lambda: win.draft_changed(), note=lambda t: win.note(t))
        self.attach_strip = self.tray.strip
        self.completer = SlashCompleter(self.input, box_overlay)
        # (@'s list, as in Meta's box: the chats, and the names the chat's folder has)
        self.refs = ChatRefCompleter(lambda: win.panel.meta.names if getattr(win, "panel", None) else None,
                                     self.input, box_overlay, self.completer,
                                     light=lambda item: (s := getattr(win, "sidebar", None)) and s.light_ref(item))
        composer = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6,
                           margin_start=12, margin_end=12, margin_bottom=6)
        composer.append(self.attach_strip)
        import inboxview
        self.reply_bar = inboxview.ReplyBar()  # (what's written answers one of the chat's asks: reply_to_ask)
        composer.append(self.reply_bar)
        composer.append(box_overlay)
        # (☰ → Read-only session hides it, as does the chat being archived or another program having it: show_composer)
        self.composer, self.read_only, self.locked, self.archived = composer, False, False, False
        win.set_send_button(busy=False)

        self.status = Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END, hexpand=True)
        ctx = self.ctx_box = chatparts.ContextUsage(window=win.shown_window)  # (Meta's too)
        self.ctx_label, self.ctx_bar = ctx.label, ctx.bar
        statusbar = Gtk.Box(spacing=12)
        statusbar.add_css_class("statusbar")
        self.working_dots = widgets.WorkingDots()
        statusbar.append(self.working_dots)
        # (left of the path: the host the chat lives on, by its name, verbatim: local for this machine)
        self.host_label = widgets.host_tag(THIS_MACHINE)
        statusbar.append(self.host_label)
        statusbar.append(self.status)
        # (cut short as the chat narrows, never holding it wide: the main area's least is what can't give way, BaudeInternal#516)
        self.tasks_label = Gtk.Label(ellipsize=Pango.EllipsizeMode.END, xalign=0)
        self.tasks_btn = Gtk.Button(visible=False, tooltip_text=wording.say("status_bar.tasks"), child=self.tasks_label)
        self.tasks_btn.add_css_class("flat")
        self.tasks_btn.add_css_class("tasks-indicator")
        self.tasks_btn.connect("clicked", lambda *_: win.show_panel(True))
        statusbar.append(self.tasks_btn)
        # (what the chat's spent, a label of its own, never cut short: the folder and the turn's figures give way,
        # however narrow the chat or long another host's path; beside the context count, the other running total)
        self.cost_label = Gtk.Label(xalign=1, tooltip_text=wording.say("status_bar.cost_tip"))
        statusbar.append(self.cost_label)
        statusbar.append(ctx)

        root = self
        self.chat_column = root
        # (a press in it: the chat's under the pointer again at once, before the chat's own controllers hear it, so a
        # selection dragged from there finds its labels, and a click after this one lands where it's made)
        press = Gtk.GestureClick(button=0, propagation_phase=Gtk.PropagationPhase.CAPTURE)
        press.connect("pressed", lambda *_: win.chat_still())
        root.add_controller(press)
        self.chat_fade = Fade(root)  # it fades lighter while the chat is swapped (switch_to)
        # the main area's tabs (panels.MainTabs, Record's too): the chat, pinned first, and code clicked in it, each
        # file a tab of its own (show_code); the tabs' bar only while there's code open
        # (⌥⌘← ⌥⌘→: back and forward through them)
        self.tabs = panels.MainTabs(shown_alone=False, reopen=win.reopen_tab)
        self.tabs.prepend(self.tabs.bar)
        self.tabs.open("chat", lambda: root, wording.say("chats.chat"), icon="baude-claude-symbolic",
                       pinned=True)  # (Claude's logo)
        self.banner = Adw.Banner(revealed=False, use_markup=True)  # (its titles: banner_text's markup)
        self.banner.connect("button-clicked", win._banner_action)
        root.append(self.banner)
        self.chat_find = chatfind.ChatFind(self.transcript, self.scroller, pane=root)  # (⌘F / Ctrl+F: find_in_chat)
        self.chat_find.undrawn, self.chat_find.beyond = win.find_undrawn, win.find_beyond
        self.chat_find.drawn = lambda: None if win.history is None else (
            win.history.shown, sum(len(job.items) + len(job.hidden) for job in self.fill_jobs))
        root.append(self.chat_find.wrap())
        # (over the part of the chat in view that's still to come above, while it's read or drawn: place_earlier_spin)
        self.earlier_spin, self.earlier_spin_y = widgets.Spinner(can_target=False, visible=False), None
        self.scroller.get_parent().add_overlay(self.earlier_spin)
        self.scroller.get_parent().connect("get-child-position", win.earlier_spin_position)
        root.append(composer)
        # (more said than the model's window holds: said over the box, its send button off, till a bigger model or a
        # new chat)
        self.exhausted = chatparts.Exhausted(self.scroller, box_overlay)
        self.drop_running = self.drop_session = None  # (a host's connection dropped: whether its claude was running
        # then, and the chat: drop)
        self.drop_timer = self.resume_reason = None  # (resume_reason: (chat, why) the next message resumes it)
        self.retrying, self.banner_kind = None, None  # (show_retry; what the banner says: update_banner)
        self.missing_session = self.missing_reason = self.retaken = self.attach_said = self.host_error = None  # (a chat its host has
        # no session for, why it couldn't be taken up again, and one taken up again for that: session_missing; the
        # kind of attach failure last said: start_remote_proc)
        self.banner_timer, self.banner_dots = None, 0  # (its ellipsis going, while it's waiting something out)
        self.outgrown = False  # (a turn ended with claude saying the prompt's too long: exhausted, show_context)
        root.append(statusbar)


class ChatAttr:
    """A BaudeWindow attribute that's its chat's (CHAT): read and set on win.chat."""

    def __init__(self, name):
        self.name = name

    def __get__(self, win, _owner=None):
        if win is None:
            return self
        return getattr(win.chat, self.name)

    def __set__(self, win, value):
        setattr(win.chat, self.name, value)


CHAT = (
        "above_changed",
        "archived",
        "attach_btn",
        "attach_said",
        "attach_strip",
        "banner",
        "banner_dots",
        "banner_kind",
        "banner_timer",
        "chat_column",
        "chat_fade",
        "chat_find",
        "clamp",
        "completer",
        "composer",
        "composer_box",
        "composer_md",
        "cost_label",
        "ctx_bar",
        "ctx_box",
        "ctx_label",
        "cull_at",
        "drop_running",
        "drop_session",
        "drop_timer",
        "earlier_spin",
        "earlier_spin_y",
        "estimate_tick",
        "exhausted",
        "fill_held",
        "fill_jobs",
        "fill_reveal",
        "fill_sweeping",
        "fill_tick",
        "follow",
        "host_error",
        "host_label",
        "input",
        "keyed_at",
        "locked",
        "looked_in",
        "missing_reason",
        "missing_session",
        "moved_at",
        "outgrown",
        "place_at",
        "queue_box",
        "queue_upto",
        "queued",
        "read_only",
        "refs",
        "reply_bar",
        "restore_scroll",
        "resume_reason",
        "retaken",
        "retrying",
        "scroll_glide",
        "scroller",
        "send_btn",
        "slack",
        "status",
        "still_timer",
        "tabs",
        "tasks_btn",
        "tasks_label",
        "text_selection",
        "thumb_held",
        "toggle_held",
        "transcript",
        "tray",
        "working_dots",
)


def forward_chat(cls):
    """cls (BaudeWindow) reaching its chat's widgets as its own, by the names CHAT lists."""
    for name in CHAT:
        setattr(cls, name, ChatAttr(name))
    return cls
