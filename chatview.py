"""chatview — a chat as Baude's window shows it (BaudeInternal#574): its conversation and what's waiting under it, the
box it's written in, the status line, its banner and find bar, its tabs (the chat pinned first, code opened from it
after), and all it does: its session, its claude, its drafts, its Signal (the chat mixins: WindowView, WindowProc,
WindowDrafts, WindowSignal, WindowRemote, CompactMarks). A window holds it in a pane of its main area (tiling.Tiles).

The window and its chat reach each other's things as their own (forward_chat): what's the chat's (CHAT_STATE, the
chat mixins' methods), asked of the window, is its chat's (win.chat); what's the window's (WIN_STATE, WIN_METHODS:
its bars, its side panel, its zoom, the Inbox, the pointer), asked of the chat, is its window's. Anything else either
hasn't, it looks for in the other."""
import collections
import sys
import time

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
from gi.repository import Adw, GLib, Gtk, Pango  # noqa: E402

import chatfind  # noqa: E402
import chatparts  # noqa: E402
import composerview  # noqa: E402
import livefeed  # noqa: E402
import panels  # noqa: E402
import pickers  # noqa: E402
import widgets  # noqa: E402
from baudelib import tokens, wording  # noqa: E402
from chatinput import AttachTray, ChatRefCompleter, SlashCompleter  # noqa: E402
from composerview import Composer  # noqa: E402
from imageviews import Fade  # noqa: E402
from markdownview import ARTIFACT_TITLES  # noqa: E402
from pickers import ChoiceDropDown, HostPicker  # noqa: E402
from sessionlist import THIS_MACHINE  # noqa: E402
from sidequestion import CompactMarks  # noqa: E402
from windowdrafts import WindowDrafts  # noqa: E402
from windowproc import WindowProc  # noqa: E402
from windowremote import WindowRemote  # noqa: E402
from windowsignal import WindowSignal  # noqa: E402
from windowview import WindowView  # noqa: E402

HEADER_SPACING = 6  # (between a header bar's widgets, as Adw.HeaderBar packs them)
MIXINS = (WindowView, WindowProc, WindowDrafts, WindowSignal, WindowRemote, CompactMarks)

# what's the chat's, kept on it (each set somewhere in the chat mixins, or as it's made; never a class's own, in
# capitals: DRAFTS, PLACES and the like are every chat's)
CHAT_STATE = frozenset((
    "_box_draft", "above_changed", "account_to", "accounts_retry", "acted_at", "activity_at", "agent_draft",
    "agent_send_pending", "agent_start_attempt", "agent_starting", "alike_keys", "always_allowed", "archived",
    "artifacts", "attach_btn", "attach_said", "attach_strip", "attachments", "background", "banner", "banner_dots",
    "banner_kind", "banner_timer", "blocks", "box_draft", "busy", "carry_box", "chat_column", "chat_fade",
    "chat_find", "chat_sent", "chunk_slots", "clamp", "claude_model", "claude_models", "code_page", "compact_kept",
    "compact_mark", "completer", "composer", "composer_box", "composer_md", "context_listed", "context_soon",
    "controls", "cost_label", "ctx_bar", "ctx_box", "ctx_label", "cull_at", "cut_continuing", "cut_pending",
    "cut_row", "cwd", "desktop_chat", "dots_timer", "draft_group", "draft_head", "draft_timer", "draft_wanted",
    "drawn_uuids", "drop_running", "drop_session", "drop_timer", "earlier_btn", "earlier_spin", "earlier_spin_y",
    "effort", "effort_dd", "end_heard", "enter_id", "estimate_tick", "estimated_per", "exhausted", "exhausted_timer",
    "fast", "fast_btn", "fast_of", "skin_greeting", "fast_quiet", "fill_frame_at", "fill_held", "fill_jobs", "fill_reveal",
    "fill_sweeping", "fill_tick", "fill_top", "folder_dialog", "folder_parts", "follow", "gone_tree", "hd",
    "held_after_revert", "held_turns", "history", "history_box", "history_final", "history_path", "history_refs",
    "host_allowed", "host_error", "host_label", "hq", "idle_look", "init_info", "input", "interrupting",
    "keep_place", "keyed_at", "left_remote", "let_go_done", "listed_begun", "local_effort", "locked", "login_asked",
    "login_card", "login_why", "looked_in", "lsp_dialog", "mesh_cards", "missing_reason", "missing_session", "mode",
    "mode_dd", "model", "model_dd", "model_names", "model_shown", "models_info", "move_after_turn", "moved_at",
    "opening_remote", "orphan_results", "outgrown", "own_mtimes", "pending", "place_at", "proc", "provider_dd",
    "provider_index", "providers_seen", "queue_box", "queue_upto", "queued", "read_at", "read_only", "ref_checkout",
    "ref_dialog", "ref_questions", "ref_surfaces", "refs", "remaking", "remote", "remote_attaching", "remote_cwd",
    "remote_opened", "remote_syncing", "remote_tried", "render_job", "render_target", "reply_bar", "reply_views",
    "restart_after_turn", "restore_scroll", "resume_pending", "resume_reason", "resume_row", "resume_shown",
    "resumed_note", "retaken", "retrying", "reverting", "rotating", "run_cwd", "said_last", "scroll_glide",
    "scroller", "seen_told", "send_after_result", "send_btn", "send_said", "sender_heads", "session_id",
    "session_title", "shown_rotated", "shown_subscription_off", "signal", "signal_pending", "slack", "status",
    "status_extra", "stick_bottom", "still_timer", "stop_left", "streamed_ids", "sub_tails", "swapping_draft",
    "switching_chat", "tabs", "tail", "task_lines", "tasks", "tasks_btn", "tasks_label", "text_selection",
    "thumb_held", "title_label", "toggle_held", "tool_cards", "tool_parent", "total_cost", "transcript", "tray",
    "turn_finished", "turn_sent", "unacked", "view_anchor", "view_path", "waiting_cards", "working_dots",
))
# what's the window's, kept on it (set as it's made, or by WIN_METHODS)
WIN_STATE = frozenset((
    "add_server_dialog", "chat", "chat_controls", "chats", "db_prefetched", "dialog", "docker", "feedback_draft",
    "header_bar", "health_light", "hover_soon", "hovered", "inbox_selected", "inbox_tabs", "kube", "lightbox",
    "main_column", "main_menu", "main_stack", "meta_back", "meta_from", "outer", "panel", "panel_btn", "panel_slide",
    "panel_width", "pointer", "poll_source", "repaint", "repaint_wait", "scene_hooks", "schema", "settings",
    "shared_page", "shell", "sidebar", "sidebar_btn", "sidebar_slide", "signal_btn", "signal_run",
    "signal_run_handler", "signal_show", "signal_show_handler", "split", "split_save", "terminal", "tiles", "toasts",
    "zoom", "zoom_css", "zoom_default", "zoom_job", "zoom_timer", "zoom_toast", "zoom_wheel",
))
# the chat mixins' methods that are the window's own: its zoom, its side panel and Meta, the Inbox, the pointer, its
# hosts' forms
WIN_METHODS = frozenset((
    "_focus_moved", "apply_full_width", "apply_zoom", "apply_zoom_keeping_place", "ask_add_host",
    "check_host_version", "check_hover", "close_meta", "github_folders", "go_up", "group_form", "hold_zoom_place",
    "host_form", "hover_link", "inbox_header", "keep_place_through_restyle", "local_server", "note_zoom_place",
    "on_ctrl_scroll", "on_fullwidth_toggled", "on_launcher_toggled", "on_pointer", "open_ask", "open_fixes",
    "open_inbox", "pane_moving", "panel_closed_by_drag", "place_split", "pointer_left", "pointer_rect",
    "providers_found", "refresh_inbox", "reopen_tab", "restart_host", "see_blocker", "selected_ask", "set_zoom",
    "show_chat", "show_meta", "show_panel", "show_restart_blockers", "show_sessions", "show_shared",
    "show_zoom_toast", "shown_tabs", "signal_menu", "spawn_form", "split_dragged", "toggle_maximised", "toggle_meta",
    "wait_host_gone", "zoom_code", "zoom_code_scroll", "zoom_frame", "zoom_schema", "zoom_show", "zoom_units",
))


class ChatView(*MIXINS, Gtk.Box):
    """A chat (see the module), win's: the window it's in. resume: its session's id, if it's one there is; model:
    the model it's asked to start on."""

    def __init__(self, win, resume=None, model=None):
        Gtk.Box.__init__(self, orientation=Gtk.Orientation.VERTICAL)
        self.win = win
        first = "chat" not in win.__dict__  # (the window's first chat)
        win.chat = self
        self.cwd = self.run_cwd = None  # set through set_cwd() once the header button exists
        self.proc = None
        self.session_id = resume
        self.remote = None  # the open chat's server, when it's a session on the network (open_remote)
        self.remote_syncing = {}  # (server key, session id) -> the fetch of its transcript under way (sync_remote)
        self.busy = False
        self.total_cost = 0.0
        self.always_allowed = {}  # (a chat's session id, None for a new one till it has one: the tools always allowed
        # in it, here and on its host)
        self.host_allowed = {}  # (a chat's session id: the tools its host said it allows always, as it was attached)
        self.chat_sent, self.listed_begun = False, None  # (the sidebar lists the open chat once it's begun)
        self.pending = {}          # control request id -> (callback(response), refused(error) or None) (request)
        self.tasks = {}            # background task id -> latest info (commands and subagents)
        self.waiting_cards = set()  # permission prompts not answered yet
        self.background = {}  # session id -> the claude of a chat left mid-turn, going on with it (detach_proc)
        self.left_remote = {}  # session id -> [its Remote, its state as last listed]: a network chat left mid-turn
        self.desktop_chat = False  # (the chat's Claude Desktop's: its claude runs here, not in the host process)
        # a past session opens read-only: its file is shown (and tailed) but no claude touches it
        # until you send a message (even resuming without a message writes to the file)
        self.resume_pending = False
        self.view_path = None
        self.tail = livefeed.Tail(self.tail_lines)  # the viewed transcript, followed as it's written
        self.resumed_note = False   # a viewed session's history is shown: mark where you took it up
        self.own_mtimes = {}        # transcript path -> its mtime when baude's own claude let go of it
        self.turn_finished = False
        self.artifacts = {}        # artifact url -> info (title, icon, version, ...)
        self.signal, self.ref_checkout = None, None     # the chat folder's Signal while it's on
        self.ref_surfaces = {}     # names the replies shown here mentioned, in order (the Signal page)
        self.reply_views = []      # Claude's replies drawn here (relinked as Signal learns their names)
        self.render_target = None  # where add() puts top-level widgets (None: the transcript)
        self.orphan_results = {}   # tool_use_id -> result whose call isn't drawn yet
        self.history = None        # a loaded session's items not drawn yet (HistoryIndex)
        self.chunk_slots = None    # the places of its earlier chunks not drawn yet (make_chunk_slots)
        self.reverting = None      # a revert not sent yet: {turn, hidden, draft, asked} (revert_to)
        self.send_after_result = None  # (a revert made mid-turn: what's in the box sent once the turn's ended: reverted)
        self.interrupting = None   # (proc, timer): an interrupt asked of it, its turn not over yet (interrupt)
        self.estimated_per = 0     # the px per item they're sized by (estimate_slots)
        self.history_refs = None   # its replies Signal's being given, a few at a time (queue_history_refs)
        self.history_path = None   # its transcript (subagents live in <it without .jsonl>/subagents/)
        self.sub_tails = {}        # agent id -> how far its transcript has been read
        if first:  # (another pane's chat leaves the others' titles)
            ARTIFACT_TITLES.clear()    # titles belong to the conversation in this window
        self.models_info = {}      # model value -> initialize's model entry
        self.effort = None
        self.local_effort = "off"  # (a model on this Mac that thinks: its own level, Claude's effort apart; none at first)
        self.model = None if model in (None, "default") else model
        self.mode = "auto"  # until you pick another mode
        self.fast = False
        self.reset_stream_state()

        self.make_header()

    def make_header(self):
        """Its controls in the window's bar while it's the chat focused (controls: its provider, fast mode, model,
        effort and mode, as Adw.HeaderBar packs its own), and its title (title_label)."""
        # None = let the CLI decide (settings / account default); shown once it reports back
        self.model_dd = pickers.ModelPicker([], wording.say("common.model"), self.on_model_changed)
        # (left of it: where the chat's model runs, each provider that has it by host: sync_providers)
        self.provider_dd = HostPicker(wording.say("chat_header.provider_tip"), self.on_provider_changed, 24)
        self.provider_dd.set_visible(False)
        self.mode_dd = ChoiceDropDown([], wording.say("chat_header.mode_tip"), self.on_mode_changed)
        self.effort_dd = ChoiceDropDown([], wording.say("chat_header.effort_tip"), self.on_effort_changed)
        self.effort_dd.set_sensitive(False)
        # (Claude's fast mode, beside the model, only while it's one that has it: on_fast_toggled, BaudeInternal#440)
        self.fast_btn = Gtk.ToggleButton(icon_name="baude-fast-symbolic", tooltip_text=wording.say("chat_header.fast_tip"),
                                         valign=Gtk.Align.CENTER, visible=False)
        self.fast_btn.add_css_class("baude-fast")
        self.fast_btn.connect("toggled", self.on_fast_toggled)
        self.controls = Gtk.Box(spacing=HEADER_SPACING)
        for w in (self.provider_dd, self.fast_btn, self.model_dd, self.effort_dd, self.mode_dd):
            self.controls.append(w)
        # (the chat's name in the text's own weight: a .heading's bold was the one bold thing up here. .title, a header
        # bar's title, for a GTK theme's title bar (theming.theme_css): over libadwaita, still the text's own weight)
        self.title_label = Gtk.Label(label=wording.say("sidebar.new_session"), max_width_chars=48,
                                     ellipsize=Pango.EllipsizeMode.END,
                                     css_classes=["title", "baude-title"],
                                     tooltip_text=wording.say("window.rename_tip", thing="session"))

    def hook_clock(self):
        """Its frame clock's "layout" heard (on_layout, place_earlier_spin), once, while it's realized."""
        self.unhook_clock()
        clock = self.get_frame_clock()
        self.clock_hooks = (clock, [clock.connect_after("layout", self.on_layout),
                                    clock.connect_after("layout", self.place_earlier_spin)])

    def unhook_clock(self):
        if (hooks := self.__dict__.pop("clock_hooks", None)) is not None:
            for handler in hooks[1]:
                hooks[0].disconnect(handler)

    def watch_seen(self):
        """Seen as its tab's picked or it's scrolled (seen_chat, scrolled_chat): its own, each pane's chat."""
        self.tabs.view.connect("notify::selected-page", lambda *_: self.seen_chat())
        self.scroller.get_vadjustment().connect("value-changed", lambda *_: self.scrolled_chat())

    TIMERS = ("dots_timer", "banner_timer", "exhausted_timer", "idle_look", "still_timer",
              "drop_timer", "send_after_result")

    def close_chat(self):
        """Its pane's closed (or its window's): its turn, if one's going on, goes on without it (detach_proc), its
        claude stopped otherwise, its draft kept, what it watches let go of."""
        self.remember_own_writes()
        if self.busy and self.proc is not None:
            self.detach_proc()
        elif self.remote is not None:
            self.let_go_proc()
        elif self.proc is not None:
            self.proc.kill()
            self.proc = None
        self.tail.stop()
        self.drop_signal()
        self.clear_transcript(closing=True)
        self.reset_stream_state()
        self.history = None
        self.unhook_clock()
        for name in self.TIMERS:  # (what's still to run for it, stopped)
            source = self.__dict__.get(name)
            if isinstance(source, int) and source and GLib.MainContext.default().find_source_by_id(source):
                GLib.source_remove(source)
            if name in self.__dict__:
                setattr(self, name, None)

    def __getattr__(self, name):
        """What isn't the chat's: its window's."""
        win = self.__dict__.get("win")
        if win is None or name.startswith("__") or name in CHAT_STATE:
            raise AttributeError(name)
        try:
            return object.__getattribute__(win, name)
        except AttributeError:
            raise AttributeError(name) from None

    def build(self):
        """Its widgets: its conversation, its box, its status line, its banner and its tabs."""
        win = self.win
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
        vadj.connect("value-changed", self.on_scrolled)
        wheel = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.VERTICAL)
        wheel.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        wheel.connect("scroll", self.on_reader_scroll)
        self.scroller.add_controller(wheel)
        # (its own scrolling and glide, each a step from where the view is: GTK's glide undid the view's moving by a
        # chunk of history drawn above it, mid-glide)
        self.scroll_glide = panels.ScrollGlide(self.scroller, lambda: bool(self.history and self.history.more),
                                                rested=self.chat_still, moved=self.reader_moved)
        # (the reader's other ways of moving it, as against GTK clamping it, the view held, or the end followed: the
        # scrollbar while it's held, the keys while they're pressed and a moment after, as GTK eases to where they go)
        self.thumb_held, self.keyed_at = False, 0.0
        thumb = Gtk.EventControllerLegacy(propagation_phase=Gtk.PropagationPhase.CAPTURE)
        thumb.connect("event", self.on_scrollbar_event)
        self.scroller.get_vscrollbar().add_controller(thumb)
        keys = Gtk.EventControllerKey(propagation_phase=Gtk.PropagationPhase.CAPTURE)
        keys.connect("key-pressed", lambda *_: setattr(self, "keyed_at", time.monotonic()) or False)
        self.scroller.add_controller(keys)
        self.connect("realize", lambda *_: self.hook_clock())  # (once while it's in the window: a pane moved is
        self.connect("unrealize", lambda *_: self.unhook_clock())  # taken out and put in again)
        # (while it's scrolled: see reader_moved; the earlier chunks drawn a little a frame: see fill_frame)
        self.moved_at, self.still_timer, self.cull_at = 0.0, None, None
        self.fill_jobs, self.fill_tick, self.fill_reveal, self.estimate_tick = collections.deque(), None, 1, None
        self.fill_held, self.looked_in = None, (None, set())  # (load_history; find_beyond)
        self.fill_sweeping, self.above_changed, self.place_at = False, False, None

        # composer (composerview.Composer: Record's too)
        self.attach_btn = Gtk.Button(icon_name="list-add-symbolic",
                                     tooltip_text=wording.say("attachments.attach_tip"))
        self.attach_btn.add_css_class("flat")
        self.attach_btn.connect("clicked", self.on_pick_attachments)
        box_overlay = self.composer_box = Composer(
            buttons=[self.attach_btn],
            send_tip=f"Send ({composerview.SEND_KEY})\nNew line: Enter\n"
                     "@: a chat, a file, a pull request…")
        self.input, self.composer_md, self.send_btn = box_overlay.input, box_overlay.markdown, box_overlay.send
        self.input.get_buffer().connect("changed", lambda *_: self.draft_changed())
        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", self.on_key)
        self.input.add_controller(keys)
        self.input.connect("paste-clipboard", self.on_paste)  # (⌘V, Ctrl+V, Shift+Insert, the menu's Paste)
        self.send_btn.connect("clicked", lambda *_: self.interrupt() if self.busy else self.on_send())
        # (the stop button, at a turn: stops it, a revert pending or not; Enter queues what's written: on_send)
        # (what's attached to it: chatinput.AttachTray's, as the Inbox's reply box has, BaudeInternal#546)
        self.tray = AttachTray(self.input, changed=lambda: self.draft_changed(), note=lambda t: self.note(t))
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
        self.set_send_button(busy=False)

        self.status = Gtk.Label(xalign=0, ellipsize=Pango.EllipsizeMode.END, hexpand=True)
        ctx = self.ctx_box = chatparts.ContextUsage(window=self.shown_window)  # (Meta's too)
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
        press.connect("pressed", lambda *_: self.chat_still())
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
        self.chat_find.undrawn, self.chat_find.beyond = self.find_undrawn, self.find_beyond
        self.chat_find.drawn = lambda: None if self.history is None else (
            self.history.shown, sum(len(job.items) + len(job.hidden) for job in self.fill_jobs))
        root.append(self.chat_find.wrap())
        # (over the part of the chat in view that's still to come above, while it's read or drawn: place_earlier_spin)
        self.earlier_spin, self.earlier_spin_y = widgets.Spinner(can_target=False, visible=False), None
        self.scroller.get_parent().add_overlay(self.earlier_spin)
        self.scroller.get_parent().connect("get-child-position", self.earlier_spin_position)
        self.skin_greeting = None  # (an empty chat's greeting, under a theme's skin with one: themeskin.dress_window)
        if (skin := sys.modules.get("themeskin")) is not None and skin.active():
            skin.dress_window(self)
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


class ToChat:
    """A window's attribute that's its chat's: read and set on win.chat (a method: its chat's, bound to it)."""

    def __init__(self, name, plain=None):
        self.name, self.plain = name, plain

    def __get__(self, win, _owner=None):
        if win is None:
            return self.plain if self.plain is not None else self
        return getattr(win.chat, self.name)

    def __set__(self, win, value):
        setattr(win.chat, self.name, value)


class ToWin:
    """A chat's attribute that's its window's: read and set on chat.win (a method: the window's, bound to it)."""

    def __init__(self, name):
        self.name = name

    def __get__(self, chat, _owner=None):
        if chat is None:
            return self
        return getattr(chat.win, self.name)

    def __set__(self, chat, value):
        setattr(chat.win, self.name, value)


def window_getattr(win, name):
    """What isn't the window's: its chat's."""
    chat = win.__dict__.get("chat")
    if chat is None or name.startswith("__") or name in WIN_STATE:
        raise AttributeError(name)
    try:
        return object.__getattribute__(chat, name)
    except AttributeError:
        raise AttributeError(name) from None


def forward_chat(cls):
    """cls (BaudeWindow, whose bases are the chat mixins too) and ChatView reaching each other's things as their own
    (see the module)."""
    own = set(vars(cls))
    for name in CHAT_STATE - own:
        setattr(cls, name, ToChat(name))
    for mixin in MIXINS:
        for name, value in vars(mixin).items():
            if name.startswith("__") or name in own or name in WIN_METHODS or name in CHAT_STATE:
                continue
            if callable(value) and not isinstance(value, (staticmethod, classmethod)):
                setattr(cls, name, ToChat(name, value))
    for name in WIN_STATE | WIN_METHODS:
        setattr(ChatView, name, ToWin(name))
    cls.__getattr__ = window_getattr
    return cls
