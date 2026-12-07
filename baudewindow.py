"""baudewindow — a Baude window (BaudeWindow): what it's made of, a restart's state, Send Feedback, a turn a restart
cut short, and its settings (SettingsDialog; Repaint, after a dialog). The rest is in its mixins: WindowView,
WindowProc, WindowDrafts, WindowSignal and WindowRemote.
"""
import collections
import os
import sys
import time
from macos import full_redraws, window_frame
from baudelib.transcripts import find_session
from baudelib import paths  # noqa: E402
from baudelib import providers as providerslib  # noqa: E402  (where the models besides Claude's run: their providers)
from baudelib import tokens  # noqa: E402  (Baude's measures: schema/tokens, the Android app's too)
from baudelib import wording  # noqa: E402  (the words Baude shows: schema/copy, Record's and the Android app's too)

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
gi.require_version("Graphene", "1.0")
from gi.repository import Adw, Gdk, Gio, GLib, GObject, Graphene, Gtk, Pango  # noqa: E402

import feedback  # noqa: E402,F401  (Menu → Send Feedback…: Record's too)
import livefeed  # noqa: E402  (a chat followed as it's written: Record's too)
import update  # noqa: E402  (a new version from git, restarted onto once idle: Record's too)
import meta  # noqa: E402  (Meta, the helper in the side panel: Record's too; see meta.py)
from feedback import FeedbackDraft, FeedbackHost  # noqa: E402,F401
import widgets  # noqa: E402  (what Record draws as Baude does: the links' logos; see widgets.py)
import chatparts  # noqa: E402
import composerview  # noqa: E402
import panels  # noqa: E402
import lightbox  # noqa: E402
import chatfind  # noqa: E402
import pickers  # noqa: E402
import theming  # noqa: E402
import meshui  # noqa: E402
from composerview import Composer  # noqa: E402,F401
from pickers import ChoiceDropDown  # noqa: E402  (a dropdown over (value, label): Record's hosts too)
from widgets import (  # noqa: E402,F401
    SCALE_MAX, SCALE_MIN, SETTINGS_KEY, scale_setting, zoom_keys, ZOOM_MAX, ZOOM_MIN, ZOOM_STEP,
    load_settings, paned_grip, save_settings, themed_icon,
)
from imageviews import Fade  # noqa: E402,F401
import markdownview  # noqa: E402
from markdownview import ARTIFACT_TITLES, MarkdownView  # noqa: E402,F401
from pickers import PALETTE_KEY, HostPicker  # noqa: E402,F401
from theming import settings_size, settings_switch  # noqa: E402,F401
from codeview import find_in_focus  # noqa: E402,F401
from kubeview import KubeView  # noqa: E402,F401
from dockerview import DockerView  # noqa: E402
import menufamily
import tiling  # noqa: E402
import chatview  # noqa: E402
import metashell  # noqa: E402
import terminalpane  # noqa: E402  (☰ → Terminal: Record's too)
from schemaview import SchemaView  # noqa: E402,F401
from startup import LAUNCHER, apply_scales, record_item, take_restart_state  # noqa: E402
from toolcards import COMMAND_TOOLS, CUT_CONTINUE, command_what  # noqa: E402
from chatinput import Attachment, AttachTray, ChatRefCompleter, SlashCompleter  # noqa: E402
from sessionlist import THIS_MACHINE, background_proc, is_desktop, network, remote_info, remote_name  # noqa: E402
from sessionsidebar import SessionSidebar  # noqa: E402
from sidequestion import CompactMarks  # noqa: E402
from refpopovers import RefPalette  # noqa: E402
from sidepanel import SidePanel  # noqa: E402
from windowview import WindowView  # noqa: E402
from windowproc import WindowProc  # noqa: E402
from windowdrafts import WindowDrafts  # noqa: E402
from windowsignal import WindowSignal  # noqa: E402
from windowremote import WindowRemote  # noqa: E402


class SettingsDialog(Adw.PreferencesDialog):
    """Menu → Settings… (⌘, on macOS, Ctrl+, elsewhere): Meta's (its model, Code mode), full-width text, the code font,
    the accent colour, Baude in
    the platform's list of apps, feedback, and the sizes, 1.0 the usual: the text's and the icons', all of them in every
    window (apply_scales), and the chat's zoom that ⌘0 / Ctrl+0 goes back to. Each takes as it's changed (the code font
    from the next start) and is kept in settings.json. (The switches are the window's actions, full-width's the menu's
    too, so the two agree; the handlers are given the row, never a closure over this dialog: see discard)"""

    def __init__(self, win):
        super().__init__(title=wording.say("window.settings_title"), content_width=820)  # (its five pages named in full)
        page = widgets.settings_page()
        page.add(meta.settings_group(win.panel.meta))  # (Record's too, and the same settings)
        group = Adw.PreferencesGroup()
        group.add(self.switch(wording.say("meta_settings.full_width"), None, "win.fullwidth"))
        group.add(self.switch(wording.say("code_view.wrap"), None, "win.codewrap"))  # (code in chats and the Code page)
        group.add(theming.settings_code_font(win, "Baude"))
        group.add(theming.settings_accent())
        import themelook
        group.add(themelook.settings_row())  # (Record's too: the one setting)
        # (one setting for all four apps: what Record's Settings, or an --install, did since shown)
        win.lookup_action("launcher").set_state(GLib.Variant.new_boolean(LAUNCHER.installed()))
        group.add(self.switch(wording.say("window.show_in", where=LAUNCHER.where), None, "win.launcher"))
        group.add(update.settings_row())  # (Record's too: the one setting)
        group.add(update.rust_daemon_row())  # (this machine's host process: Rust's or Python's)
        group.add(theming.notifications_row())  # (Record's too)
        self.version_row = update.version_row()
        group.add(self.version_row)
        page.add(group)
        sizes = Adw.PreferencesGroup(title=wording.say("window.size"))
        self.text_row = self.size_row(wording.say("meta_settings.text_scale"), None, scale_setting("text_scale"),
                                      lambda size: win.set_scale("text_scale", size), key="text_scale")
        self.icon_row = self.size_row(wording.say("meta_settings.icon_scale"), None, scale_setting("icon_scale"),
                                      lambda size: win.set_scale("icon_scale", size), key="icon_scale")
        # (the chat's zoom: what ⌘0 goes back to)
        self.zoom_row = self.size_row(wording.say("meta_settings.global_scale"), None, win.zoom_default,
                                      win.set_zoom_default, ZOOM_MIN, ZOOM_MAX, key="zoom_default")
        for row in (self.text_row, self.icon_row, self.zoom_row):
            sizes.add(row)
        page.add(sizes)
        group = Adw.PreferencesGroup()
        self.feedback_row = Adw.ButtonRow(title=wording.say("fixes.send_feedback"), end_icon_name="go-next-symbolic")
        # (this goes first: the captures are of the window, not of this over it)
        self.feedback_row.connect("activated", lambda row: (row.get_ancestor(Adw.Dialog).close(), win.open_feedback()))
        group.add(self.feedback_row)
        page.add(group)
        page.set_title(wording.say("subscriptions.general"))
        page.set_icon_name("emblem-system-symbolic")
        self.add(page)
        import subscriptionpage
        self.add(subscriptionpage.Page(win))
        import depsview
        self.add(depsview.Page(win))
        import telemetryview
        self.add(telemetryview.Page(win))
        import accessview
        self.add(accessview.Page(win))

    switch = staticmethod(settings_switch)  # (widgets': Record's Settings has them too)
    size_row = staticmethod(settings_size)


class Repaint(Gtk.Widget):
    """Over the whole window, drawing nothing but for a frame when asked (flash): a change across all of it, which makes
    all of that frame's picture new. GTK 4.24's macOS backend shows a window as tiles, each given the new picture only
    where a frame changed something; as a dialog's opening settles over a maximized window, some lose theirs, and the
    app beneath shows through everywhere but the dialog until the whole window changes (see dialog_shown). Not
    needed while every frame draws all of the window (macos.full_redraws, on by default)."""

    TINT = Gdk.RGBA()
    TINT.red = TINT.green = TINT.blue = 0.0
    TINT.alpha = 2 / 255  # (black, all but clear: not to be seen, but a change; 1/255 is about where GDK's clear ends)

    def __init__(self):
        super().__init__(can_target=False, can_focus=False)
        self.frames, self.flashes = None, 0  # (frames: the flash's so far, None while not lit)

    def flash(self):
        self.flashes += 1
        if self.frames is None:
            self.add_tick_callback(Repaint.tick)
        self.frames = 0
        self.queue_draw()

    @staticmethod
    def tick(self, _clock):
        """At the start of a frame: lit for the one after the flash (a tick comes before the frame's drawing), then
        not."""
        self.frames += 1
        if self.frames < 2:
            return True
        self.frames = None
        self.queue_draw()
        return False

    def do_snapshot(self, snap):
        if self.frames is not None:
            snap.append_color(Repaint.TINT, Graphene.Rect().init(0, 0, self.get_width(), self.get_height()))


@chatview.forward_chat
class BaudeWindow(WindowView, WindowProc, WindowDrafts, WindowSignal, WindowRemote, CompactMarks, Adw.ApplicationWindow,
                  FeedbackHost, theming.AccentFade):
    def do_snapshot(self, snapshot):
        self.snapshot_fading(snapshot, Adw.ApplicationWindow)  # (theming.AccentFade: the accent changed, fading)

    def __init__(self, app, opts):
        super().__init__(application=app, title="Baude", default_width=900, default_height=800)
        # the chat it opens with: its state now, its widgets once the window's bar is made (ChatView.build)
        chatview.ChatView(self, opts.resume, opts.model)
        self.pointer = (0.0, 0.0)  # where the pointer is (a Signal popover points at the link clicked)
        if not os.path.exists(paths.settings_path()):  # a new installation: full-width text from the start (save_settings)
            save_settings()
        self.settings = load_settings()
        self.zoom = min(ZOOM_MAX, max(ZOOM_MIN, float(load_settings().get("zoom", 1.0))))
        self.zoom_default = round(min(ZOOM_MAX, max(ZOOM_MIN, float(self.settings.get("zoom_default") or 1.0))), 2)  # (Ctrl+0's)
        self.zoom_css = Gtk.CssProvider()
        Gtk.StyleContext.add_provider_for_display(self.get_display(), self.zoom_css,
                                                  Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 1)

        # header
        header = Adw.HeaderBar()
        # (the chat's own controls, its model, effort and mode among them, and its title: ChatView.make_header; the
        # header shows the focused chat's: chat_focused)
        self.set_cwd(opts.cwd)
        self.sidebar_btn = Gtk.ToggleButton(icon_name="sidebar-show-symbolic",
                                            tooltip_text="Sessions sidebar (Ctrl+B)")
        header.pack_start(self.sidebar_btn)
        import healthlight  # (this machine's host's health, and the notices shown lately: BaudeInternal#521)
        from sessionlist import local_host
        self.health_light = healthlight.HealthLight(local_host, THIS_MACHINE)
        header.pack_start(self.health_light)
        header.set_title_widget(self.chat.title_label)
        self.panel_btn = Gtk.ToggleButton(icon_name="sidebar-show-right-symbolic",
                                          tooltip_text=wording.say("side_panel.toggle_tip") + " (Ctrl+Alt+B)")
        # (in sections as Record's: the chat's, the view's, the views over the window, the app's)
        menu = Gio.Menu()
        menu.append(record_item(), "win.record")
        menu.append(wording.say("window.copy_transcript"), "win.copyreport")
        menu.append(wording.say("window.read_only"), "win.readonly")
        view = Gio.Menu()
        view.append(wording.say("window.maximise"), "win.maximise")  # (both bars away, and back: #523)
        view.append(wording.say("meta_settings.full_width"), "win.fullwidth")
        view.append(wording.say("code_view.wrap"), "win.codewrap")
        menu.append_section(None, view)
        tools = Gio.Menu()  # (Kubernetes, Docker, Databases, Terminal, Browser: menufamily.attach)
        menu.append_section(None, tools)
        usage = Gio.Menu()  # (the usage of the subscription the chat runs under: subscriptionpage.attach_menu_usage)
        menu.append_section(None, usage)
        app_menu = Gio.Menu()
        item = Gio.MenuItem.new(wording.say("window.settings_title"), "win.settings")
        item.set_attribute_value("accel", GLib.Variant.new_string(SETTINGS_KEY))  # (its key, shown beside it)
        app_menu.append_item(item)
        app_menu.append(wording.say("changelog.title"), "win.changelog")
        app_menu.append(wording.say("mesh_versions.title"), "win.mesh")  # (Record's too)
        item = Gio.MenuItem.new(wording.say("fixes.send_feedback"), "win.feedback")
        item.set_attribute_value("accel", GLib.Variant.new_string(widgets.FEEDBACK_KEY))
        app_menu.append_item(item)
        app_menu.append(wording.say("window.ongoing_feedback"), "win.fixes")
        app_menu.append(wording.say("code_apart.restart_app", app="Baude"), "win.restart")
        app_menu.append(wording.say("code_apart.restart_daemon"), "win.restartdaemon")
        app_menu.append(wording.say("code_apart.quit_app", app="Baude"), "win.quitall")  # (a full shutdown)
        menu.append_section(None, app_menu)
        self.main_menu = menu
        menu_btn = Gtk.MenuButton(icon_name="open-menu-symbolic", menu_model=menu,
                                  tooltip_text=wording.say("chat_header.menu"))
        import subscriptionpage
        menufamily.attach(self, menu_btn, tools)  # (each on the host picked, or, from its caret, another; Record's too)
        subscriptionpage.attach_menu_usage(self, menu_btn, usage)  # (the chat's subscription's usage, Record's too)
        self.signal_btn = Gtk.MenuButton(icon_name=themed_icon("insert-link-symbolic", "emblem-symbolic-link-symbolic"),
                                         popover=self.signal_menu())
        header.pack_end(menu_btn)
        header.pack_end(self.panel_btn)
        header.pack_end(self.signal_btn)
        self.chat_controls = Gtk.Box()  # (the focused chat's: ChatView.controls)
        self.chat_controls.append(self.chat.controls)
        header.pack_end(self.chat_controls)
        prefs = Gio.SimpleAction.new("settings", None)
        prefs.connect("activate", lambda *_: self.open_settings())
        self.add_action(prefs)
        fullwidth = Gio.SimpleAction.new_stateful(
            "fullwidth", None, GLib.Variant.new_boolean(bool(self.settings.get("full_width"))))
        fullwidth.connect("change-state", self.on_fullwidth_toggled)
        self.add_action(fullwidth)
        markdownview.code_wrap_action(self)  # (Wrap long lines: code in chats and the Code page)
        panels.maximise_action(self, self.toggle_maximised)  # (the chat alone, and back: #523)
        launcher = Gio.SimpleAction.new_stateful("launcher", None,
                                                 GLib.Variant.new_boolean(LAUNCHER.installed()))
        launcher.connect("change-state", self.on_launcher_toggled)
        self.add_action(launcher)
        readonly = Gio.SimpleAction.new_stateful("readonly", None, GLib.Variant.new_boolean(False))
        readonly.connect("change-state", lambda a, v: self.set_read_only(v.get_boolean()))
        self.add_action(readonly)
        dbschema = Gio.SimpleAction.new("dbschema", None)
        dbschema.connect("activate", lambda *_: self.schema.open())
        self.add_action(dbschema)
        kube = Gio.SimpleAction.new("kube", None)
        kube.connect("activate", lambda *_: self.kube.open())
        self.add_action(kube)
        docker = Gio.SimpleAction.new("docker", None)
        docker.connect("activate", lambda *_: self.docker.open())
        self.add_action(docker)
        browser = Gio.SimpleAction.new("browser", None)  # (Emission's window on the host picked in the sidebar)
        browser.connect("activate", lambda *_: menufamily.open_browser(self))
        self.add_action(browser)
        terminal = Gio.SimpleAction.new("terminal", None)  # (a terminal on the host picked in the sidebar)
        terminal.connect("activate", lambda *_: self.terminal.open())
        self.add_action(terminal)
        record = Gio.SimpleAction.new("record", None)
        record.connect("activate", lambda *_: self.open_record())
        self.add_action(record)
        feedback = Gio.SimpleAction.new("feedback", None)
        feedback.connect("activate", lambda *_: self.open_feedback())
        self.add_action(feedback)
        report = Gio.SimpleAction.new("copyreport", None)
        report.connect("activate", lambda *_: self.copy_report())
        self.add_action(report)
        fixes_action = Gio.SimpleAction.new("fixes", None)
        fixes_action.connect("activate", lambda *_: self.open_fixes())
        self.add_action(fixes_action)
        changelog = Gio.SimpleAction.new("changelog", None)  # (☰ → Changelog, Record's too)
        changelog.connect("activate", lambda *_: update.changelog_dialog().present(self))
        self.add_action(changelog)
        mesh = Gio.SimpleAction.new("mesh", None)  # (☰ → Mesh, Record's too)
        mesh.connect("activate", lambda *_: meshui.mesh_dialog(network()).present(self))
        self.add_action(mesh)
        self.feedback_draft = None
        restart = Gio.SimpleAction.new("restart", None)
        restart.connect("activate", lambda *_: self.restart_app())
        self.add_action(restart)
        restart_daemon = Gio.SimpleAction.new("restartdaemon", None)  # (as the banner's Restart Daemon)
        restart_daemon.connect("activate", lambda *_: self.restart_host())
        self.add_action(restart_daemon)
        quit_all = Gio.SimpleAction.new("quitall", None)  # (☰ → Quit Baude: Baude, its daemon and Emission)
        quit_all.connect("activate", lambda *_: self.get_application().quit_everything(self))
        self.add_action(quit_all)

        # the chat: its conversation, its box, its status line, its banner and its tabs (chatview.ChatView), the first
        # pane of the main area's
        self.chat.build()
        # (the chat's pane, the first of the main area's (tiling.Tiles): the inside, set into the frame the bar, the
        # sessions and the panel are, as every pane is)
        self.chats = [self.chat]
        self.tiles = tiling.Tiles(self, self.chat, lambda: self.sidebar.new_hosts(),
                                  lambda key: menufamily.remote_of(self, key), self.open_chat_view)
        # the Inbox: a page of its own in the main area, in place of the chat's tabs while it's shown (open_inbox),
        # with tabs of its own: the Inbox's list pinned first (✉), each ask opened in a tab after it (BaudeInternal#326)
        self.inbox_tabs = panels.MainTabs(reopen=self.reopen_tab)
        self.inbox_tabs.add_css_class("inbox-tabs")  # (for a theme's CSS: the Inbox's pane, apart from the chat's)
        self.inbox_tabs.prepend(self.inbox_tabs.bar)
        widgets.inside(self.inbox_tabs, under_bar=True)
        self.main_stack = Gtk.Stack(hexpand=True, vexpand=True)
        self.main_stack.add_named(self.tiles, "chat")
        self.main_stack.add_named(self.inbox_tabs, "inbox")
        self.panel = SidePanel(self)
        self.main_stack.add_named(self.panel.meta, "meta")  # (Meta, in the main area as the Inbox is: show_meta)
        import shareddocs
        self.shared_page = shareddocs.SharedPage(self)  # (the Shared docs, from their row under Meta: show_shared, #448)
        self.main_stack.add_named(self.shared_page, "shared")
        widgets.over_scene(widgets.inside(self.shared_page, under_bar=True))  # (opaque over a theme's scene, as Meta)
        widgets.over_scene(self.panel.meta)  # (over a theme's scene: opaque, as what covers the window is)
        widgets.inside(self.panel.meta.talk, under_bar=True)  # (set in as the chat's and the Inbox's are: no gap at
        # its start, the sidebar's rule was drawn over it, BaudeInternal#567)
        self.apply_full_width(bool(self.settings.get("full_width")))  # (its column as the chat's)
        self.main_stack.connect("notify::visible-child", lambda *_: self.sidebar.main_shown(
            self.main_stack.get_visible_child_name()) if getattr(self, "sidebar", None) is not None else None)
        # a plain split: same background on both sides, a 1px rule between them, no shadow;
        # drag the rule to resize the panel. It stops where the chat's at its least (what it has, its cards' lines, its
        # composer): the panel never goes over the chat, nor does the sessions' rule push it under the panel
        self.panel.set_visible(False)
        self.panel.set_size_request(260, -1)  # (narrower still where its page allows; its switcher scrolls)
        # (Meta shell's minibuffer under the main area, as wide as it: metashell.MetaShell, Ctrl+/)
        self.shell = metashell.MetaShell(self)
        self.main_column = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, hexpand=True, vexpand=True)
        self.main_column.append(self.main_stack)
        self.main_column.append(self.shell)
        self.split = paned_grip(Gtk.Paned(orientation=Gtk.Orientation.HORIZONTAL, start_child=self.main_column,
                                          end_child=self.panel, resize_start_child=True, resize_end_child=False,
                                          shrink_start_child=False, shrink_end_child=False, wide_handle=False))
        self.split.add_css_class("main-split")
        self.split.add_css_class("inside-before")
        # the width you drag the panel to is kept: when it opens again, and when it shows code (settings.json:
        # "panel_width"); only a drag of the rule sets it, not the window resizing nor Baude placing it
        self.panel_width, self.split_save = self.settings.get("panel_width"), None
        self.split.connect("notify::position", lambda *_: self.split_dragged())
        self.panel_slide = panels.PaneSlide(self.split, self.panel, [self.panel_btn])
        self.panel_slide.closed_by_drag = self.panel_closed_by_drag
        self.panel.connect("notify::visible", lambda *_: self.panel.get_visible() and self.place_split())
        self.sidebar = SessionSidebar(self)
        for pane in (self.sidebar.scroller, self.panel.meta.scroll):  # (see pane_moving)
            hand = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.VERTICAL,
                                             propagation_phase=Gtk.PropagationPhase.CAPTURE)
            hand.connect("scroll", BaudeWindow.pane_touched)
            pane.add_controller(hand)
            pane.get_vadjustment().connect("value-changed", BaudeWindow.pane_scrolled)
        network().listen(self.network_changed)
        if BaudeWindow.forget_gone not in network().listeners:  # (once, for the app)
            network().listen(BaudeWindow.forget_gone)
        providerslib.listen(self.providers_found)  # (Ollama started, a model pulled, an endpoint added: the pickers)
        self.outer = paned_grip(Gtk.Paned(orientation=Gtk.Orientation.HORIZONTAL, start_child=self.sidebar,
                                          end_child=self.split, resize_start_child=False, resize_end_child=True,
                                          shrink_start_child=False, shrink_end_child=False, wide_handle=False))
        self.outer.add_css_class("main-split")
        self.outer.add_css_class("inside-after")
        # the binding copies the button's state on creation, so set the button first
        self.sidebar.set_visible(self.settings.get("sidebar", True))
        self.sidebar_slide = panels.PaneSlide(self.outer, self.sidebar, [self.sidebar_btn], end=False)
        self.sidebar.connect("notify::visible", lambda *_: save_settings(sidebar=self.sidebar.get_visible()))
        tv = Adw.ToolbarView()
        tv.add_css_class("baude-frame")  # (the bar, the sessions, the panel: theming.CSS)
        tv.add_top_bar(header)
        tv.set_content(self.outer)
        self.header_bar = header
        tv.add_bottom_bar(self.make_capture_bar())  # (feedback.FeedbackHost: Capture while one's pending)
        self.toasts = widgets.toast_log(Adw.ToastOverlay(child=tv))  # (each kept to go back to: healthlight's Recent)
        self.zoom_toast = None
        self.zoom_timer = self.zoom_job = None
        self.zoom_wheel = 0.0  # Ctrl+scroll that hasn't added up to a step yet
        self.lightbox = lightbox.Lightbox(self)
        self.schema = SchemaView(self)
        self.kube = KubeView(self)
        self.docker = DockerView(self)
        self.terminal = terminalpane.TerminalView(self, self.terminal_host)  # (☰ → Terminal: over it, as Kubernetes)
        host = Gtk.Overlay(child=self.toasts)
        host.add_overlay(self.schema)
        host.add_overlay(self.kube)
        host.add_overlay(self.docker)
        host.add_overlay(self.terminal)
        host.add_overlay(self.lightbox)
        self.repaint, self.repaint_wait = Repaint(), None
        host.add_overlay(self.repaint)
        self.set_content(host)
        self.connect("notify::visible-dialog", BaudeWindow.dialog_shown)
        # (where a theme's scene goes, behind it all, and what it shows: themescene, made only with one drawn)
        import themescene
        themescene.hook(self, {"host": host, "stage": lambda: self.main_stack, "items": self.sidebar.scene_items,
                               "open": self.sidebar.open_scene_item, "shot": self.scene_shot,
                               "glass": self.scene_glass})

        self.meta_from = None  # (where the focus was last outside the side panel: close_meta)
        self.connect("notify::focus-widget", BaudeWindow._focus_moved)
        sc = Gtk.ShortcutController(scope=Gtk.ShortcutScope.GLOBAL)
        for triggers, fn in (("<Control>n", lambda: self.sidebar.new_chat()), ("<Control>o", self.show_sessions),
                             # (Ctrl+Alt+B the panel on the right, as VS Code's secondary sidebar)
                             ("<Control><Alt>b", lambda: self.show_panel(not self.panel_slide.target)),
                             (widgets.META_KEY, self.toggle_meta),
                             (widgets.SHELL_KEY, lambda: self.shell.toggle()),
                             # (⌘K / Ctrl+K: every name in the glossary, searched, as an editor's command palette)
                             (PALETTE_KEY, lambda: RefPalette(self).present(self)),
                             (SETTINGS_KEY, self.open_settings),
                             (zoom_keys("w"), lambda: self.shown_tabs().close_current()),  # (a code tab: the chat
                             (widgets.NAV_KEYS["back"], lambda: self.shown_tabs().back()),  # stays; ⌥⌘ ← → ↑: a
                             (widgets.NAV_KEYS["forward"], lambda: self.shown_tabs().forward()),  # browser's back, forward, up)
                             (widgets.NAV_KEYS["up"], lambda: self.go_up()),
                             (zoom_keys("plus", "<Shift>plus", "equal", "KP_Add"),
                              lambda: self.zoom_schema(+1) or self.zoom_code(+1) or
                              self.set_zoom(self.zoom + ZOOM_STEP)),
                             (zoom_keys("minus", "underscore", "KP_Subtract"),
                              lambda: self.zoom_schema(-1) or self.zoom_code(-1) or
                              self.set_zoom(self.zoom - ZOOM_STEP)),
                             (zoom_keys("0", "KP_0"),
                              lambda: self.zoom_schema(0) or self.zoom_code(0) or self.set_zoom(self.zoom_default))):
            for t in triggers.split():
                sc.add_shortcut(Gtk.Shortcut.new(Gtk.ShortcutTrigger.parse_string(t),
                                                 Gtk.CallbackAction.new(lambda *_, fn=fn: fn() or True)))
        self.add_controller(sc)
        # Ctrl+B the sessions on the left, as an editor's sidebar. Ctrl+F: the find bar of the code the focus is in
        # (the Kubernetes view's YAML or logs), else the Kubernetes view's filter while it's open (it covers the
        # window, so not the find bar of a Code page under it), else the Code page's find bar if that's showing. Both
        # before the focused widget: macOS's text boxes take Ctrl+B / Ctrl+F as Emacs's back / forward. ⌘F on a Mac
        # too; and past those, the chat the focus is in (Meta, a side question, a subagent), else the main chat
        widgets.first_keys(self, (("<Control>b F9", lambda: self.sidebar_slide.toggle()),
                                  ("<Meta>l <Control>l", lambda: bool(
                                      self.get_visible_dialog() is None and
                                      not any(w.get_visible() for w in (self.terminal, self.lightbox, self.kube,
                                                                        self.docker, self.schema)) and
                                      self.panel_slide.target and getattr(self, "panel", None) and
                                      self.panel.browser.focus_address())),
                                  (" ".join(m + "f" for m in widgets.ZOOM_MODS),
                                   lambda: find_in_focus(self) or self.kube.find() or self.docker.find() or
                                   self.schema.start_find() or
                                   self.find_in_chat())))
        import telemetryview
        telemetryview.watch(self, "baude", network())  # (its chats' activity, told to this machine's host)
        ctrl_scroll = Gtk.EventControllerScroll(flags=Gtk.EventControllerScrollFlags.VERTICAL)
        ctrl_scroll.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)
        ctrl_scroll.connect("scroll", self.on_ctrl_scroll)
        ctrl_scroll.connect("scroll-end", lambda *_: setattr(self, "zoom_wheel", 0.0))  # a new swipe starts afresh
        self.add_controller(ctrl_scroll)
        drop = Gtk.DropTarget.new(GObject.TYPE_NONE, Gdk.DragAction.COPY)
        drop.set_gtypes([Gdk.FileList, Gdk.Texture])
        drop.set_propagation_phase(Gtk.PropagationPhase.CAPTURE)  # before the TextView's own text drop
        drop.connect("drop", lambda *a: self.chat.on_drop(*a))  # (into the chat with the keys)
        self.add_controller(drop)
        self.apply_zoom()
        apply_scales(self.get_display())
        theming.apply_accent(self.get_display())  # (Settings → Accent Colour)
        theming.watch_settings(BaudeWindow.settings_changed)  # (and each as it's changed in Record, or another Baude)
        self.connect("close-request", lambda *_: self.window_closing() or False)

        motion = Gtk.EventControllerMotion(propagation_phase=Gtk.PropagationPhase.CAPTURE)
        motion.connect("motion", self.on_pointer)
        motion.connect("leave", lambda *_: self.pointer_left())
        self.add_controller(motion)
        self.hover_soon, self.hovered, self.db_prefetched = None, None, (None, 0.0)  # (see hover_link)
        self.signal_pending = None  # (a new chat's switches, till it has an id to keep them under)
        on, links = self.chat_signal(self.session_id)
        self.signal_run.set_active(on)
        self.signal_show.set_active(links)
        self.set_signal(save=False)
        self.connect("notify::is-active", lambda *_: self.is_active() and self.links_on_focus())
        self.connect("notify::is-active", lambda *_: self.is_active() and self.seen_chat())
        self.chat.watch_seen()  # (each chat's: its tab picked, it scrolled, it's seen: ChatView.watch_seen)
        keys = Gtk.EventControllerKey(propagation_phase=Gtk.PropagationPhase.CAPTURE)  # (a key, wherever: you're here)
        keys.connect("key-pressed", lambda *_: (self.acted(), False)[1])
        self.add_controller(keys)
        meshui.watch_github(self, BaudeWindow.github_folders, BaudeWindow._github_changed)
        self.signal_run_handler = self.signal_run.connect("notify::active", lambda sw, _p: self.set_signal(on=sw.get_active()))
        self.signal_show_handler = self.signal_show.connect("notify::active",
                                                            lambda sw, _p: self.set_signal(links=sw.get_active()))

        update.watch_input(self)  # (what quiet reads: a new version waits while you're at it)
        theming.warm_shaders(self)  # (the first window's: after its first frame)
        restore = take_restart_state(getattr(opts, "restore", None))
        if restore:
            self.session_id = restore.get("session_id") or self.session_id
            self.model, self.mode = restore.get("model") or self.model, restore.get("mode") or self.mode
        if restore and restore.get("remote") and (r := network().find(self.session_id)) is not None:
            self.open_remote(remote_info({**r.sessions[self.session_id], "server": r}))  # (its server's, again)
        elif self.session_id and (info := find_session(self.session_id)):
            self.view_session(info["path"])
        self.poll_source = GLib.timeout_add(1000, self.poll_chats)
        if restore:
            self.apply_chat_signal()  # (the restored chat's own switches)
            self.apply_restart_state(restore)
        if self.proc is None:  # (a network session's is its server's, attached to already: open_remote)
            self.start_proc()
        self.apply_read_only()  # (a session opened read-only before)
        self.focus_composer()

    # ---- its chats (chatview.ChatView), each in a pane of the main area (tiling.Tiles)
    def chat_focused(self, view):
        """view the chat with the keys: the window's bar shows its controls and title, the side panel its subagents,
        processes and artifacts, the sidebar its row; what's asked of the window (win.chat) is asked of it."""
        if view is self.__dict__.get("chat") or view not in self.chats:
            return
        self.chat = view
        if (old := self.chat_controls.get_first_child()) is not None:
            self.chat_controls.remove(old)
        self.chat_controls.append(view.controls)
        self.header_bar.set_title_widget(view.title_label)
        view.show_title(getattr(view, "session_title", None))  # (the window's title: its)
        MarkdownView.remote, MarkdownView.base_dir = view.remote, view.run_cwd  # (links drawn from now on: its)
        self.panel.reset()
        for task in view.tasks.values():
            self.panel.update_task(task)
        for info in view.artifacts.values():
            self.panel.update_artifact(info)
        on, links = view.chat_signal(view.session_id) if view.session_id else \
            (view.signal_pending or view.chat_signal(None))  # (its Signal's switches, as apply_chat_signal sets them)
        for switch, value, handler in ((self.signal_run, on, self.signal_run_handler),
                                       (self.signal_show, links, self.signal_show_handler)):
            switch.handler_block(handler)
            switch.set_active(value)
            switch.handler_unblock(handler)
        if (action := self.lookup_action("readonly")) is not None:  # (☰ → Read-only session: its)
            action.set_state(GLib.Variant.new_boolean(bool(view.read_only)))
        self.sidebar.fill()  # (its row picked, its Bot's pages)

    def open_chat_view(self, ref=None):
        """A chat for a new pane (tiling.Tiles' open_chat): ref's (a chat's id, as the sidebar lists it) opened in
        it, or a new one in the window's folder. Returns it, built, not yet the chat with the keys."""
        info = self.sidebar.find_info(ref) if ref else None
        if ref and info is None:
            raise ValueError(f"No chat {ref!r}: Meta's app_index chats lists them, each with its id.")
        was = self.chat
        view = chatview.ChatView(self)  # (the window's chat while it's made: what it reaches through the window, its)
        try:
            view.build()
            view.watch_seen()
            view.set_cwd(was.cwd)
            self.chats.append(view)
            view.apply_full_width(bool(self.settings.get("full_width")))
            if info is not None:
                if info.get("remote") is not None and not info.get("unsaved"):
                    view.open_remote_soon(info)
                else:
                    view.switch_to(lambda: view.resume_session(info))
            view.start_proc() if info is None and view.proc is None else None
        finally:
            self.chat = was
        return view

    def chat_closed(self, view):
        """view's pane closed: its chat let go of (a turn going on goes on: detach_proc), its draft kept."""
        if view not in self.chats or len(self.chats) == 1:
            return
        self.chats.remove(view)
        if self.chat is view:
            self.chat_focused(self.chats[0])
        view.close_chat()

    def chat_pane(self, ref):
        """The pane of the chat ref (its id, or the start of it), if it's open in this window."""
        ref = str(ref or "")
        return next((t for t in self.tiles.chats() if ref and (t.info["view"].session_id or "").startswith(ref)),
                    None)

    def focus_session(self, sid):
        """The pane of the chat sid focused, if it's open in this window but not the chat with the keys: True."""
        if (tile := self.chat_pane(sid)) is None or tile.info["view"] is self.chat:
            return False
        self.tiles.focused(tile)
        tile.info["view"].focus_composer()
        return True

    def window_closing(self):
        """The window's closing: each pane's chat let go of (the chats without the keys first, their turns left
        with them), then every chat's claude stopped, a turn left mid-way ended, as one chat's always were."""
        for view in [v for v in self.chats if v is not self.chat]:
            view.close_chat()
        for view in self.chats:
            if view.proc is not None:
                view.proc.kill()
            for p in list(view.background.values()):
                view.let_go_background(p)
        for sq in self.panel.side_questions():
            sq.close()
        self.drop_draft_retry()
        self.panel.memory.stop()  # (what's written in a Bot's memory saved)
        self.panel.browser.stop()  # (its watch let go of)
        self.tiles.end_all()  # (the panes' terminals and browsers)
        self.drop_signal()
        GLib.idle_add(self.let_go)

    def network_changed(self):
        """The network changed: told to each chat (each as it's the window's: what's the window's done once)."""
        for view in list(self.chats):
            view.on_network()

    def poll_chats(self):
        for view in list(self.chats):
            view.poll_tail()
        return True

    # ---- restart, keeping what's on screen
    # ---- feedback (Menu → Send Feedback…)
    def terminal_host(self):
        """(where, name): the host picked in the sidebar's dropdown, for ☰ → Terminal (this machine's, if none)."""
        r = self.view_remote()
        if r is None:
            return {"via": "local"}, THIS_MACHINE
        return r.where, remote_name(r)

    def view_remote(self):
        """The host picked's Remote (None: this machine), for the Kubernetes and database views (kubehost.picked); while
        ☰ opens one on another host from its caret, that host's (family_host: menufamily.open_family)."""
        if getattr(self, "family_host", None) is not None:
            return menufamily.remote_of(self, self.family_host) or None
        return self.sidebar.shown_remote()

    def open_record(self):
        """Record (record.py, beside this file) reading this chat, on its Read tab in whichever notebook's open. One
        running already is handed the chat."""
        path = getattr(self, "history_path", None)
        widgets.open_record(self, ["--chat", path] if path and os.path.exists(path) else [])

    def feedback_context(self):
        """What a note sent from here says it came from (feedback.save_feedback)."""
        return [f"- session: {self.session_id or '-'} ({getattr(self, 'session_title', None) or 'untitled'})",
                wording.say("report.folder_line", folder=self.cwd),
                f"- Baude: {os.path.join(os.path.dirname(os.path.realpath(__file__)), 'baude.py')}"]

    def feedback_transcripts(self):
        return feedback.report_lines([(wording.say("report.the_chat"), self.report),
                                        ("Meta", self.panel.meta.report)])

    def capture_areas(self):
        """The window's parts, by name, for the text a capture records."""
        return {self.sidebar: "sidebar", self.scroller: "chat", self.panel: "side panel",
                self.composer_box: "input box", self.status.get_parent(): "status bar", self.header_bar: "header",
                self.banner: "banner", self.kube: "Kubernetes", self.docker: "Docker",
                self.schema: "databases", self.lightbox: "image",
                self.terminal: "terminal"}

    def inbox_state(self):
        """What of the Inbox a restart puts back (BaudeInternal#372): whether its page was shown, the asks open in its
        tabs (by host key and id) and the one shown; None if it wasn't opened."""
        tabs = getattr(self, "inbox_tabs", None)
        if tabs is None or tabs.get(("inbox",)) is None:
            return None
        current = tabs.current()
        asks = [list(k[1:]) for k in tabs.pages if isinstance(k, tuple) and k and k[0] == "ask"]
        shown = next((list(k[1:]) for k, page in tabs.pages.items() if isinstance(k, tuple) and k and k[0] == "ask"
                      and panels.tab_child(page) is current), None)
        return {"shown": self.main_stack.get_visible_child_name() == "inbox", "asks": asks, "ask": shown}

    def put_inbox(self, state):
        """The Inbox as a restart found it (inbox_state): its asks' tabs opened again (those still there), the one
        shown shown, its page shown if it was."""
        if not isinstance(state, dict):
            return False
        for key, aid in state.get("asks") or ():
            self.open_ask(key, aid, select=False)
        if state.get("shown"):
            self.open_inbox()
            if state.get("ask"):
                self.open_ask(*state["ask"])
        return False

    def restart_state(self):
        """What a restart brings back: the chat, where it was scrolled to, the window, and whatever's being written: the
        draft (its caret and attachments too), its queue, a side question typed over their list, a Feedback note put
        aside, the Feedback tab's reply. The other chats' drafts are every window's: BaudeApp.restart's."""
        adj = self.scroller.get_vadjustment()
        fixes_page = self.tabs.get(("fixes",))
        dirty = self.flush_host_draft()  # (a host's chat's typing: to its host, and kept dirty till it's taken)
        for view in self.chats:  # (the other panes' chats: their drafts every window's, as a chat left is)
            if view is not self.chat and (key := view.draft_key()):
                view.keep_draft(key, view.queue_state())
        return {
            "panes": self.tiles.saved() if len(self.tiles.tiles()) > 1 else None,  # (put back: Tiles.restore)
            "cwd": self.run_cwd, "session_id": self.session_id, "viewing": self.resume_pending,
            "cut": bool(self.busy and self.remote is None and self.proc is not None),  # (Baude's claude: cut here)
            "remote": self.remote.key if self.remote is not None else None,  # (a network session's server)
            "at_bottom": self.stick_bottom,
            "from_bottom": widgets.from_end(adj),
            "chunk": None if self.stick_bottom else self.view_chunk(),  # (open_at)
            "draft": widgets.typed_text(self.input), "caret": widgets.caret_of(self.input), "draft_dirty": dirty,
            "btw_draft": widgets.typed_text(self.panel.btw_ask.input),  # (a side question typed, not yet asked)
            "attachments": [a.state() for a in self.attachments],
            "queue": self.queue_saved(q) if (q := self.queue_state()) else None,  # (the open chat's: put_queue)
            "feedback_draft": self.feedback_draft.state() if self.feedback_draft else None,
            "fixes": fixes_page.state() if fixes_page else None, "fixes_shown": self.tabs.current() is fixes_page,
            "inbox": self.inbox_state(),  # (the Inbox's page and its asks' tabs, the one shown: #372)
            "model": self.model, "mode": self.mode, "cost": self.total_cost,
            "size": [self.get_width(), self.get_height()], "maximized": self.is_maximized(),
            "frame": window_frame(self),  # (macOS: the display it's on, where; put back by put_back)
            "panel": self.panel.get_visible(),
            "maximised": self.maximised,  # (the bars that were shown before it was maximised: put back after it)
            "places": self.PLACES,  # (where the other chats were left: open_at)
        }

    def apply_restart_state(self, state):
        if state.get("cut"):  # (a Desktop chat's turn this restart cut short: said once it's drawn, show_cut)
            self.cut_pending = time.time()
        for sid, place in (state.get("places") or {}).items():
            self.PLACES.setdefault(sid, place)
        hosts = self.remote is not None and self.hd_open() and bool(self.draft_key())  # (a host's chat: its text
        # its host's, put in as it opened, what this window had taken there before the restart; typing its host
        # hadn't taken yet put back over it below, and saved)
        if (widgets.typed_text(self.input) or self.attachments) and not hosts:  # (one its chat took as it opened,
            self.keep_draft(self.draft_key())                   # another window's: kept for it, this window's own
            # put back below)
        if state.get("size") and not state.get("maximized"):
            self.set_default_size(*state["size"])
        theming.put_back(self, state.get("frame"), state.get("maximized"))  # (where it was, on macOS)
        if state.get("panel"):
            self.show_panel(True)
        if isinstance(state.get("maximised"), list) and len(state["maximised"]) == 2:  # (maximised as it restarted:
            self.maximised = tuple(bool(x) for x in state["maximised"])  # still, its bars to come back)
            self.lookup_action("maximise").set_state(GLib.Variant.new_boolean(True))
        if state.get("draft") and (not hosts or state.get("draft_dirty")):
            self.input.get_buffer().set_text(state["draft"])
        elif state.get("draft") and not widgets.typed_text(self.input):  # (a host's chat's, its host's copy not in yet:
            self.set_box(state["draft"])  # as it was, at once, not dirty: its host's put over it as it attaches, #393)
        if state.get("draft"):
            widgets.put_caret(self.input, state.get("caret"))
        if state.get("btw_draft"):
            self.panel.btw_ask.input.get_buffer().set_text(state["btw_draft"])
        for att in state.get("attachments") or ():
            self.add_attachment(Attachment.from_state(att))
        if state.get("queue"):
            self.put_queue(self.queue_loaded(state["queue"]))
        if state.get("feedback_draft"):
            self.feedback_draft = FeedbackDraft.from_state(state["feedback_draft"])
        if state.get("cost"):
            self.total_cost = max(self.total_cost, float(state["cost"]))
            self.update_status()
        if state.get("fixes"):
            self.open_fixes(select=bool(state.get("fixes_shown"))).restore(state["fixes"])
        if state.get("inbox"):
            GLib.timeout_add(1500, lambda: self.put_inbox(state["inbox"]) and False)  # (once the hosts have said
            # their asks, as they're reached again)
        if self.resume_pending and not state.get("viewing"):
            # baude itself was running this session: nobody else is writing it
            self.tail.last_written, self.tail.turn_open = 0.0, False
            self.update_banner()
        if state.get("panes"):  # (the panes as they were, once the sidebar's listed the chats in them)
            GLib.timeout_add(800, lambda: self.tiles.restore(state["panes"]) and False)
        self.stick_bottom = bool(state.get("at_bottom", True))
        if not self.stick_bottom and not (self.history and state.get("chunk") and self.place_chunk(state["chunk"])):
            # hold the place (measured from the bottom) while the history lays out and images load
            self.restore_scroll = (float(state.get("from_bottom") or 0), time.monotonic() + 2.0)

    def restart_app(self):
        """☰ → Restart Baude: every window (BaudeApp.restart)."""
        self.get_application().restart()

    def idle(self):
        """Nothing a restart would cut short or take from under you (update.Updater): restart_blockers."""
        return not self.restart_blockers()

    def restart_blockers(self):
        """What a restart of Baude waits for in this window, said (the Update bar's tooltip), [] for none: a
        command of Baude's own claude's running (a Desktop chat's; a host's chats go on through a restart, commands and
        all), a side question's follow-up being written (that doesn't come back; what's typed elsewhere does:
        restart_state), a dialog or a capture open, and you at it (the window you're in, something typed, clicked or
        scrolled in it in the last minute). Not the model writing: a turn cut short there is resumed (show_cut)."""
        why = [f"running: {w}" for w in self.own_commands()]
        if any(sq.text().strip() and sq.writing.get_sensitive() for sq in self.panel.side_questions()):
            why.append("a side question's reply being written")
        bar = getattr(self, "capture_bar", None)
        if self.get_visible_dialog() is not None or (bar is not None and bar.get_reveal_child()):
            why.append(wording.say("window.blocker_dialog"))
        if not update.quiet(self):
            why.append(wording.say("window.blocker_using"))
        return why

    def own_commands(self):
        """The commands Baude's own claudes are running for this window (a Desktop chat's, here or left mid-turn): what a
        restart of Baude would stop. A host's chats' aren't: they go on through it."""
        out = []
        if self.proc is not None and self.remote is None:
            out += [command_what(c.input) for c in self.tool_cards.values()
                    if c.base in COMMAND_TOOLS and c.state == "running"]
            out += [t.get("description") or wording.say("task_notes.unnamed") for t in self.running_tasks()
                    if t.get("task_type") != "local_agent"]
        for p in self.background.values():
            out += list((getattr(p, "commands", None) or {}).values())
        return out

    # ---- a turn cut short by a restart (this chat's host's, or this Baude's for a Desktop chat): said at the chat's
    # end, with Continue, till something's sent to it
    def cut_state(self):
        """When a turn of this chat's was cut short by a restart, or None."""
        if self.remote is not None:
            return (self.remote.sessions.get(self.session_id) or {}).get("cut")
        return getattr(self, "cut_pending", None)

    def show_cut(self, cut=None):
        """The line at the chat's end that says a restart cut its last turn short (cut: when, as cut_state; None, gone),
        put last again if it's already there (what's drawn after it, a chunk of the chat, is above it)."""
        row = getattr(self, "cut_row", None)
        if row is not None and row.get_parent() is not None:
            row.get_parent().remove(row)
        self.cut_row = None
        if not cut:
            return self.show_resume(self.resume_state())
        row = Gtk.Box(spacing=8, halign=Gtk.Align.START)
        row.add_css_class("cut-note")
        going = getattr(self, "cut_continuing", False)  # (Continue pressed, the turn not started yet: said, not asked)
        said = Gtk.Label(label=wording.say("cut_short.continuing") if going else wording.say("cut_short.line"), xalign=0)
        said.add_css_class("dim-label")
        if going:
            row.append(widgets.Spinner())
            row.append(said)
        else:
            go = Gtk.Button(label=wording.say("common.continue"), tooltip_text=wording.say("cut_short.tip", message=CUT_CONTINUE))
            go.connect("clicked", lambda *_: self.continue_cut())
            row.append(said)
            row.append(go)
        self.transcript.append(row)
        self.cut_row = row
        self.show_resume(self.resume_state())  # (after it: last)

    # ---- a turn a usage limit stopped, resumed by the chat's host once the limit resets (hostresume): said at the
    # chat's end, with Cancel, till it's sent or cancelled
    def resume_state(self):
        """When this chat's host will carry it on after a usage limit (its listing's resume_at), or None."""
        if self.remote is None:
            return None
        return (self.remote.sessions.get(self.session_id) or {}).get("resume_at")

    def show_resume(self, at=None):
        """The line at the chat's end that says when its host resumes it ("Resumes at 3:20 PM"), and its Cancel (at:
        when, as resume_state; None, gone), put last again if it's there already."""
        row = getattr(self, "resume_row", None)
        if row is not None and row.get_parent() is not None:
            row.get_parent().remove(row)
        self.resume_row, self.resume_shown = None, at
        if not at:
            return
        import subscriptionpage
        row = Gtk.Box(spacing=8, halign=Gtk.Align.START)
        row.add_css_class("cut-note")
        said = Gtk.Label(label=subscriptionpage.resume_line(at), xalign=0)
        said.add_css_class("dim-label")
        cancel = Gtk.Button(label=wording.say("common.cancel"))
        cancel.connect("clicked", lambda *_: self.cancel_resume())
        row.append(said)
        row.append(cancel)
        self.transcript.append(row)
        self.resume_row = row

    def cancel_resume(self):
        """Cancel: the chat's host told not to resume it; the line gone as its listing says so."""
        sid, r = self.session_id, self.remote
        if r is None or not sid:
            return
        self.show_resume(None)

        def done(answer):
            from baudelib import wire
            if answer.get("op") == "error":
                widgets.toast(self, wording.say("limit_resume.not_cancelled",
                                                why=wire.said(answer) or wording.say("bot_browser.host_said_no")))
                if self.session_id == sid:
                    self.show_resume(self.resume_state())
        r.request({"op": "resume_cancel", "session": sid}, done)

    def continue_cut(self):
        """Continue: the chat told to carry on, as you'd tell it (what's attached and typed left for what you send)."""
        if self.composer_box.gates:
            return
        self.cut_waiting = self.cut_state() or time.time()  # (its line again, if Continue can't be sent after all)
        self.cut_pending = None
        self.cut_continuing = True
        self.send_text(CUT_CONTINUE)
        if not self.busy:  # (not sent yet: its host still starting, said as Continuing…; or it couldn't be: Continue back)
            self.show_cut(self.cut_waiting)

    def continue_failed(self, sid=None):
        """Continue's message couldn't be sent (its host refused the chat, or never came up): the line back as it was,
        its Continue to press again; sid: only if this window's still on that chat and it hasn't been sent since."""
        if not getattr(self, "cut_continuing", False) or sid is not None and self.session_id != sid or self.busy:
            return
        self.cut_continuing = False
        self.cut_pending = getattr(self, "cut_waiting", None) or time.time()
        self.show_cut(self.cut_pending)

    # ---- settings
    def open_settings(self):
        """Menu → Settings… (one at a time: the key again while it's open leaves it)."""
        if isinstance(self.get_visible_dialog(), SettingsDialog):
            return self.get_visible_dialog()
        dialog = SettingsDialog(self)
        dialog.present(self)
        return dialog

    # macOS: once a dialog has opened, the whole window drawn afresh (see Repaint), unless every frame already is
    REPAINT_AFTER_DIALOG = sys.platform == "darwin" and not full_redraws()  # (baude.py's FULL_REDRAWS, set before gi)

    def scene_shot(self):
        """A theme's scene's shot for what the window shows: inbox, home (the chat empty, the scene its stage) or
        chat (Meta and the Shared docs too: opaque over it, widgets.over_scene)."""
        shown = self.main_stack.get_visible_child_name()
        if shown == "inbox":
            return "inbox"
        return "home" if shown == "chat" and self.transcript.get_first_child() is None and \
            self.tabs.current() in (None, self.chat_column) else "chat"

    def scene_glass(self, shot, panes=True):
        """What's on glass over a theme's scene in shot, [(widget, its corners' radius in px)]: the scene's blurred under
        each. The full-screen panes (panes: unless the skin leaves them clear), the chat once it has something in it
        and the Inbox; the box you write in over the stage; the sidebar, whole, as frosted as the chat (BaudeInternal#457);
        the side panel's pages, open (its switcher stands on the scene: a skin's shelf of presents, #460)."""
        out = [(self.sidebar, 0)]
        if shot == "chat" and panes:
            out.append((self.tabs, 0))
        elif shot == "inbox" and panes:
            out.append((self.inbox_tabs, 0))
        elif shot == "home":
            out.append((self.composer_box, tokens.px("radius.composer")))
        if self.panel.get_visible():
            out.append((self.panel.stack, 0))
        return out

    def dialog_shown(self, _pspec):
        if self.REPAINT_AFTER_DIALOG and self.get_visible_dialog() is not None and self.repaint_wait is None:
            self.repaint_wait = [None, time.monotonic()]  # (the frame last seen, and since when this has waited)
            GLib.timeout_add(100, self.repaint_when_still)

    def repaint_when_still(self):
        """Every 100ms: once no frame has come since the last look (the dialog's opening done, which is when the tiles
        go), or after a second (something else animating), the window's flash."""
        clock = self.get_frame_clock()
        if clock is None:  # (closed meanwhile)
            self.repaint_wait = None
            return False
        frame = clock.get_frame_counter()
        if frame != self.repaint_wait[0] and time.monotonic() - self.repaint_wait[1] < 1.0:
            self.repaint_wait[0] = frame
            return True
        self.repaint_wait = None
        self.repaint.flash()
        return False

    def set_zoom_default(self, zoom):
        """Settings → Size → Global Scale: the zoom Ctrl+0 (⌘0) goes back to; the chat goes to it now, to show it, and
        every other window's that was at the one before (zoom_default_changed)."""
        zoom = round(min(ZOOM_MAX, max(ZOOM_MIN, zoom)), 2)
        save_settings(zoom_default=zoom)
        for win in Gtk.Window.list_toplevels():
            if isinstance(win, BaudeWindow) and win is not self:
                win.zoom_default_changed(zoom)
        self.zoom_default = zoom
        self.set_zoom(zoom)

    def zoom_default_changed(self, zoom):
        """The Global Scale changed elsewhere (another window, another app): Ctrl+0 (⌘0) goes back to zoom now, and a
        chat that was at the one before goes to it too (one zoomed apart stays as it is)."""
        zoom = round(min(ZOOM_MAX, max(ZOOM_MIN, zoom)), 2)
        following = self.zoom == self.zoom_default
        self.zoom_default = zoom
        if following:
            self.set_zoom(zoom)

    @staticmethod
    def settings_changed(keys, _before):
        """Shared settings changed in another app here (theming.watch_settings): the text's and the icons' sizes, and
        the Global Scale, in every window. (The accent's taken already; Meta's are meta.settings_changed's.)"""
        display = Gdk.Display.get_default()
        if keys & {"text_scale", "icon_scale"}:
            if BaudeWindow.scale_timer:
                GLib.source_remove(BaudeWindow.scale_timer)
            BaudeWindow.scale_timer = GLib.timeout_add(150, BaudeWindow.scales_changed, display)
        if "code_wrap" in keys:
            markdownview.apply_code_wrap(load_settings().get("code_wrap"))
        if "zoom_default" in keys:
            zoom = float(load_settings().get("zoom_default") or 1.0)
            for win in Gtk.Window.list_toplevels():
                if isinstance(win, BaudeWindow):
                    win.zoom_default_changed(zoom)

    scale_timer = None  # (one for the display, as the sizes are)

    def set_scale(self, key, size):
        """Settings → Size → Text or Icons ("text_scale", "icon_scale"): kept, and every window at it a moment after the
        last change (the text's restyles them all: once for a few quick clicks)."""
        save_settings(**{key: round(min(SCALE_MAX, max(SCALE_MIN, size)), 2)})
        if BaudeWindow.scale_timer:
            GLib.source_remove(BaudeWindow.scale_timer)
        BaudeWindow.scale_timer = GLib.timeout_add(150, BaudeWindow.scales_changed, self.get_display())

    @staticmethod
    def scales_changed(display):
        BaudeWindow.scale_timer = None
        for win in Gtk.Window.list_toplevels():  # (each chat keeps its place, as through a zoom)
            if isinstance(win, BaudeWindow) and win.get_display() == display:
                win.keep_place_through_restyle()
        apply_scales(display)
        return False

    def take_background(self, session_id):
        """The claude still at a turn in a chat left mid-turn, from whichever window left it: None if there's none."""
        if (p := background_proc(session_id, BaudeWindow)) is not None:
            p.owner.background.pop(p.key, None)
            p.owner.sidebar.restate()
        return p

    def destroy(self):
        self.drop_signal()  # (destroyed without being closed: its Signal is let go too)
        super().destroy()
        self.let_go()

    def _banner_action(self, *_args):
        if self.banner_kind == "missing":
            self.new_chat_on_host()
        elif self.banner_kind == "disabled":
            import subscriptionpage
            subscriptionpage.open_subscriptions(self)
        elif self.banner_kind == "apart":
            self.act_host_apart()
        elif self.banner_kind == "host_err" and (err := getattr(self, "host_error", None)) and err[3]:
            err[3][1]()  # (its action: Restart It, say)

    def live_elsewhere(self):
        """Is the viewed session one Claude Desktop runs, and is it writing it now? Desktop runs its chats itself, so a
        second writer here would interleave two conversations in its transcript: that's kept from it (update_banner).
        No other chat is: a host's session (this machine's or another's), one this machine's host hasn't taken up yet,
        one another window or a terminal's claude has open too. Several writers at once is how those are used, and
        what's sent mid-turn waits for the turn's end. Not Baude's own claude at a turn in a Desktop chat left
        mid-turn, which writing here takes over (begin_resume). A host's Desktop chat (another machine's, or one this
        machine's host has taken up): while its host says Desktop's writing it (elsewhere)."""
        if self.remote is not None:
            return bool((self.remote.sessions.get(self.session_id) or {}).get("elsewhere"))
        if not self.resume_pending:
            return False
        if not (self.desktop_chat or is_desktop(self.session_id)):
            return False
        return self.tail.in_use() and background_proc(self.session_id, BaudeWindow) is None
