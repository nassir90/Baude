//! The window drawn: the header bar, the sessions sidebar, the chat (transcript, composer, status line) and the side
//! panel, in the desktop's layout
//! and sizes (schema/tokens), dressed by the theme's skin where it has one.

use super::lightbox::{LargeView as _, LargeViewHost as _};
use frontend_gpui::composer_corner::{self, Corner, HOLD_WORDS};
#[allow(unused_imports)]
use frontend_gpui::resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _};
use std::{collections::BTreeSet, rc::Rc};

use client_core::{
    chat::{self, ChatSetting},
    copy::say,
    desktop::{self, Dot},
    history::ChatBlock,
    state::SidebarGrouping,
    wire::types::SessionState,
};
use gpui::{
    AnyElement, App, ClickEvent, Context, Anchor, Div, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Window, anchored, deferred, div, img, list, prelude::FluentBuilder, px, relative,
    svg,
};
use gpui_kit::press::{OpensOnPress as _, PicksOnRelease as _};
use gpui_kit::{
    ActiveTheme, Selectable, Sizable, TitleBar,
    button::{Button, ButtonVariants},
    input::Input,
    menu::ContextMenuExt as _,
    text::{TextView, TextViewStyle},
};

use super::{
    Menu, Shell, sidebar_tree as tree,
    skin::{Skin, hsla},
};
use baude_theme::stylesheet::Node;

pub(super) fn session_highlight(query: &str, cx: &App) -> Option<(String, Hsla)> {
    let query = query.trim();
    (!query.is_empty()).then(|| {
        (query.to_owned(), frontend_gpui::theme::token_or("found.match", gpui::hsla(0.13, 1., 0.5, 0.3), cx))
    })
}

/// Baude's frame and the boxes in it, as the package's CSS names them (GTK's nodes and classes).
pub(super) const FRAME: Node = Node::new("box", &["baude-frame"]);
const SIDEBAR: Node = Node::new("box", &["baude-sidebar", "session-sidebar"]);
pub(super) const INSIDE: Node = Node::new("box", &["baude-inside"]);

pub(super) const SIDEBAR_WIDTH: f32 = 250.;
/// The sidebar's narrowest, and its widest as a share of the window, dragged.
pub(super) const SIDEBAR_LEAST: f32 = 180.;
const SIDEBAR_MOST: f32 = 0.4;

/// The sidebar's right edge being dragged (Shell::sidebar_drag holds where it started).
#[derive(Clone)]
pub(super) struct SidebarDrag;
pub(super) struct SidebarDragGhost;
impl gpui::Render for SidebarDragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Shell {
    /// Where the chat's room starts from the window's left: past the left bar, or, the bar shut, its 8 px gutter (as
    /// the right edge's with the panel shut: BaudeInternal#702); none with panes open.
    pub(super) fn left_edge(&self) -> f32 {
        self.sidebar_drawn().max(if self.quad.is_some() { 0. } else { 8. })
    }

    /// The left bar's width as it's drawn now: sliding, where the slide's got to; shut, 0.
    pub(super) fn sidebar_drawn(&self) -> f32 {
        match self.sidebar_slide {
            Some(slide) => (slide.at(client_core::rt::Instant::now()) as f32).min(self.sidebar_room.max(SIDEBAR_LEAST)),
            None if self.sidebar => self.sidebar_wide(),
            None => 0.,
        }
    }

    /// As wide as the left bar is open: what it was dragged to, or what the window has room for if that's less now (the
    /// side panel opened, the window narrowed), till it has it again.
    fn sidebar_wide(&self) -> f32 {
        self.sidebar_width.min(self.sidebar_room).max(SIDEBAR_LEAST)
    }

    /// What a window this wide has for the left bar: the chat at its least, beside the side panel at its own while
    /// that's open.
    fn room_for_sidebar(&self, window: f32) -> f32 {
        let panel = if self.view.side_panel_open { client_core::side_panel::width::LEAST as f32 } else { 0. };
        window - 8. - panel - frontend_gpui::side_pages::CHAT_LEAST
    }

    /// The left bar slid open or shut, from wherever it's got to, as the side panel is.
    pub(super) fn set_sidebar(&mut self, show: bool, cx: &mut Context<Self>) {
        if show == self.sidebar {
            return;
        }
        let from = self.sidebar_drawn();
        self.sidebar = show;
        if show {
            self.sidebar_width = self.sidebar_after.take().unwrap_or(self.sidebar_width);
        }
        let to = if show { self.sidebar_wide() } else { 0. };
        self.sidebar_slide = client_core::side_panel::slide::Slide::if_moving(from.into(), to.into(), cx.reduce_motion());
        cx.notify();
    }

    /// Whether any of the left bar's drawn this frame, the next asked for while it slides.
    fn sidebar_moves(&mut self, window: &mut Window) -> bool {
        if self.sidebar_slide.is_some_and(|slide| slide.done(client_core::rt::Instant::now())) {
            self.sidebar_slide = None;
        }
        if self.sidebar_slide.is_some() {
            window.request_animation_frame();
        } else if let Some(width) = self.sidebar_after.take() {
            self.sidebar_width = width;
        }
        self.sidebar_shown()
    }

    fn sidebar_shown(&self) -> bool {
        self.sidebar || self.sidebar_slide.is_some()
    }

    /// The sidebar dragged wider or narrower: between its least and a share of the window; dragged all the way to the
    /// window's left edge, it shuts, as the side panel does dragged to the right (width::dragged's SHUT, BaudeInternal
    /// #696): held shut while the pointer's there, opening again if it's dragged back out, its width as the drag found
    /// it for when it's next opened.
    pub(super) fn sidebar_dragged(&mut self, event: &gpui::DragMoveEvent<SidebarDrag>, window: &Window, cx: &mut Context<Self>) {
        let Some((x, from)) = self.sidebar_drag else { return };
        let whole = f32::from(window.viewport_size().width);
        let most = (whole * SIDEBAR_MOST).min(self.room_for_sidebar(whole)).max(SIDEBAR_LEAST);
        let want = from + f32::from(event.event.position.x) - x;
        if want <= client_core::side_panel::width::SHUT as f32 {
            if self.sidebar {
                self.set_sidebar(false, cx);
                // (once it's out of sight: its rows would move as it goes)
                self.sidebar_after = Some(from);
            }
            return;
        }
        let to = want.clamp(SIDEBAR_LEAST, most);
        if !self.sidebar || (to - self.sidebar_width).abs() >= 0.5 {
            self.sidebar_after = None;
            self.sidebar_width = to;
            self.set_sidebar(true, cx);
            // (still sliding open: to where the pointer has it now)
            if let Some(slide) = self.sidebar_slide.as_mut() {
                slide.to = to.into();
            }
            cx.notify();
        }
    }
}

pub(super) use frontend_gpui::ui::{Metrics, column, flat, icon, row, tinted};

impl Shell {
    /// The focus kept on something this window draws. Left on what it no longer draws (an overlay closed with its
    /// field focused, a pane or the quad closed with its box or terminal focused, Meta's box while the shell's drawn in
    /// a frame) or on nothing, gpui sends keys to its root view alone, past every listener of the window's: Esc, ⌘/,
    /// typing all went nowhere and only scrolling worked (owner, 2026-12-14, "GPUI dying under the hood"). Given back
    /// to Meta's box while its shell's open here, else to the chat's box, and said in the log.
    fn focus_drawn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.drawing_inactive
            || gpui_kit::WindowExt::has_active_dialog(window, cx)
            || gpui_kit::WindowExt::has_active_sheet(window, cx)
            || !window.is_window_active()
        {
            return;
        }
        if !self.drawn_focus.lost(&self.root_focus, window, cx) {
            return;
        }
        let meta_here = self.voice.drawer && self.voice.drawer_frame.is_none();
        let chat_here = self.aside.is_none() && !self.view.inbox_open && self.area.overlays.is_empty();
        // (Meta's box where its shell's open here; the chat's where it's drawn; else the window's root, always drawn,
        // its keys (Esc, ⌘/, ⌘K) reached again)
        let (to, which) = if let Some(focus) = self.lightbox_focus(window).filter(|_| self.area.overlays.is_empty()) {
            (focus.clone(), "the media viewer")
        } else if meta_here {
            (gpui::Focusable::focus_handle(self.meta.input.read(cx), cx), "Meta's box")
        } else if chat_here {
            (gpui::Focusable::focus_handle(self.composer.read(cx), cx), "the chat's box")
        } else {
            (self.root_focus.clone(), "the window")
        };
        if window.focused(cx).is_some() {
            eprintln!("baude: the focus was on something this window doesn't draw: given back to {which}");
        }
        to.focus(window, cx);
    }
}

impl Shell {
    /// Called in the bubble phase, after the focused view has had first refusal.
    /// Short-circuit at the first dismissal, even if it restores composer focus.
    fn escape_shell(&mut self, modifiers: gpui::Modifiers, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if std::mem::take(&mut self.pick_frame) || self.voice.draft_menu.take().is_some() {
            return true;
        }
        if !self.area.overlays.is_empty() {
            self.close_overlay(cx);
            return true;
        }
        if frontend_gpui::signal_ui::dismiss_popover(self) {
            return true;
        }
        if self.row_menu_open.take_if(|m| m.over(window.window_handle())).is_some() {
            return true;
        }
        if self.lightbox_over(window) {
            self.escape_viewer(window, cx);
            return true;
        }
        if self.menu.take().is_some() || std::mem::take(&mut self.voice.menu)
            || self.at_list.take().is_some() || self.slash_list.take().is_some()
        {
            return true;
        }
        if self.voice.drawer {
            self.voice.drawer = false;
            self.voice.drawer_frame = None;
            self.composer.update(cx, |i, cx| i.focus(window, cx));
            return true;
        }
        // (what has the keys first: a find bar, a side question's thread)
        if self.escape_find(window, cx) || super::side_panel::lists::escape(self, window, cx) || self.agent_pane_escape(window, cx) {
            return true;
        }
        let meta_shown = self.aside == Some(super::Aside::Meta);
        if self.picks.clear()
            || (meta_shown && self.meta_cancel_revert(window, cx))
            || (!meta_shown && self.reverting.is_some() && self.cancel_revert(window, cx))
            || self.inbox_clear_selection()
        {
            return true;
        }
        if self.escape_chat(modifiers, window, cx) {
            return true;
        }
        if modifiers == gpui::Modifiers::default() && self.chat_busy() && !self.read_only().0
            && gpui::Focusable::focus_handle(self.composer.read(cx), cx).is_focused(window)
        {
            self.stop_turn(cx);
            return true;
        }
        false
    }

    /// Escape in the active chat, whichever window it's in: its selection let go of, its find closed, else what's being
    /// dictated into its box.
    pub(super) fn escape_chat(&mut self, modifiers: gpui::Modifiers, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // (a press alone selects nothing, and one on a picture never tells the chat it was let go of)
        if self.chat_sel.as_ref().is_some_and(|s| s.selects()) {
            self.chat_sel_clear(cx);
        } else if let Some(find) = if self.pane() == super::chat_select::SelPane::Meta { self.meta.find.clone() } else { self.find.clone() } {
            find.update(cx, |find, cx| find.close(window, cx));
        } else {
            return modifiers == gpui::Modifiers::default() && self.escape_dictation(window, cx);
        }
        true
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "linux")]
        {
            use client_core::prefs::GeneralSettings as _;
            self.window_logo.sync("baude", self.area.settings.accent(), window);
        }
        // A worker can invalidate several windows between network refreshes.
        super::md_links::set_base(self.link_base());
        frontend_gpui::link_pills::set_place(self.pull_place());
        frontend_gpui::fixes_ui::watch_notes(self, cx);
        // (this window's own page state read while it's drawn: ⌘N's windows each their own)
        super::side_panel::signal::enter(cx.entity_id());
        // (under a dialog it would take the keyboard from it: once that's closed)
        if self.area.overlays.is_empty() {
            super::side_panel::signal::show_view(self, window, cx);
        }
        // (a Bot's browser hosted here: out of sight unless the Browser page draws it this frame)
        #[cfg(target_os = "macos")]
        frontend_gpui::emission::host::hide_in(window.window_handle().window_id(), cx);
        self.focus_drawn(window, cx);
        // (the open chat told seen once you're looking at its end: its unread dot cleared everywhere)
        self.tell_seen(cx);
        // (another model picked: its context usage asked again, Context Exhausted following it)
        self.usage_follow_model(cx);
        // (a Continue pressed: done once the chat's host lists it as carried on)
        self.follow_end_lines();
        // (the sign-in card's: a finished one let go of, its code's box made)
        #[cfg(feature = "snapshot")]
        if self.login.scene.as_deref() == Some("expired") && self.shown.is_empty() {
            Rc::make_mut(&mut self.history).blocks = vec![
                ChatBlock::User("Check the release notes.".into()),
                ChatBlock::ApiError(super::chat_login::EXPIRED_REASON.into()),
            ];
            self.reshape_rebuilt();
        }
        self.login_follow(window, cx);
        // (a view moved out of another window: over this one, its title saying it)
        if let Some((kind, host)) = self.view_out.take() {
            let name = self.res_host_name(&host);
            use frontend_gpui::resources::ResourceWindow;
            let title = match kind {
                ResourceWindow::Docker => {
                    self.open_docker(Some(host), None, window, cx);
                    "window.docker"
                }
                ResourceWindow::Kubernetes => {
                    self.open_kube(Some(host), None, window, cx);
                    "window.kubernetes"
                }
                ResourceWindow::Databases { sample } => {
                    self.open_databases_on(Some(host), sample, window, cx);
                    if sample { self.databases_sample(); }
                    "window.database_schemas"
                }
            };
            window.set_window_title(&format!("Baude · {} · {name}", say(title, &[])));
        }
        // (only where the box is what's shown: not under a page, the Inbox or a dialog)
        let had = self.area.overlays.is_empty().then(|| self.dialog_took.take()).flatten();
        if std::mem::take(&mut self.focus_box) && self.area.overlays.is_empty() {
            // (what an update's dialog took the keys from, if it's still here)
            if let Some(had) = had.filter(|had| self.root_focus.contains(had, window)) {
                window.focus(&had, cx);
            } else if let Some(focus) = self.lightbox_focus(window) {
                window.focus(focus, cx);
            } else if !self.view.inbox_open && self.aside.is_none() {
                self.composer.update(cx, |s, cx| s.focus(window, cx));
            }
        }
        // (a refused message, a hung-up call's unsent words put back in their chat's box)
        if !self.put_in_box.is_empty() {
            self.put_back(window, cx);
        }
        // (host-hold: once its button is drawn)
        let button = self.host_button_bounds.get();
        if self.scene_path.is_some() && self.scene_host_hold && button.is_none() {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        } else if let Some(path) = self.scene_path.take() {
            if self.scene_host_hold && let Some(button) = button {
                self.begin_host_press(button.center(), window, cx);
            }
            self.area_ready(path, window, cx);
        }
        // (the lightbox scene: the newest picture opened large, as a click on it would; lightbox:ZOOM, the oldest, zoomed
        // so far once it's open)
        if self.scene_lightbox.is_some() && !self.shown.is_empty() {
            let mut all = self.pictures();
            let zoom = self.scene_lightbox.filter(|z| *z > 0.);
            if !all.is_empty() {
                self.scene_lightbox = None;
                let me = if zoom.is_some() { all.swap_remove(0) } else { all.swap_remove(all.len() - 1) };
                self.open_picture(&me, None, window, cx);
                if let Some(zoom) = zoom {
                    self.lightbox_zoom(zoom, None, window, cx);
                }
            }
        }
        #[cfg(feature = "snapshot")]
        self.scene_linked(window, cx);
        self.scene_row_menu(window, cx);
        self.older_if_near_top(cx);
        self.put_draft(window, cx);
        // (the palette:Q scene: ⌘K opened once the window's settled, Q typed in its search; at:TEXT: TEXT typed into
        // the box a key at a time once it's its host's, its @ list up)
        if let Some(q) = self.scene_palette.as_ref()
            && self.scene_type_since.get_or_insert_with(std::time::Instant::now).elapsed() > std::time::Duration::from_millis(2500)
        {
            let q = q.clone();
            self.scene_palette = None;
            frontend_gpui::palette::PaletteOps::open_palette(self, &q, window, cx);
        } else if self.scene_palette.is_some() {
            window.request_animation_frame();
        }
        let box_ready = self.view.selected_chat.is_none() || self.host_draft_open();
        if let Some((text, at)) = self.scene_at.as_mut()
            && box_ready
        {
            if let Some(ch) = text.get(*at).copied() {
                *at += 1;
                let composer = self.composer.clone();
                if cfg!(feature = "snapshot") && ch == '\t' {
                    composer.update(cx, |input, cx| input.focus(window, cx));
                    window.dispatch_action(Box::new(gpui_kit::input::IndentInline), cx);
                } else {
                    // (as a key pressed: the / list opens only on one)
                    composer.update(cx, |input, cx| gpui::EntityInputHandler::replace_text_in_range(input, None, &ch.to_string(), window, cx));
                }
                window.request_animation_frame();
            } else {
                self.scene_at = None;
            }
        }
        self.bullets_follow(window, cx);
        self.at_list_follow(cx);
        // (the subscription list open with no picker now (another model, another chat): closed)
        if self.menu == Some(Menu::Account) && self.account_picker(cx).is_none() {
            self.menu = None;
        }
        // (a double-clicked word, found as the views were last painted: selected, as a drag over it would)
        if let Some((a, b)) = gpui_kit::text::take_word(window.window_handle().window_id()) {
            self.chat_select_between(a, b, cx);
        }
        // (the terminal[:TEXT] scene: ☰ → Terminal on this machine's host once it's reachable, TEXT typed with Enter)
        if self.scene_terminal.is_some()
            && self.frame.local.as_ref().is_some_and(|h| self.network.client(h).is_some())
            && let Some(text) = self.scene_terminal.take()
        {
            self.open_terminal(None, window, cx);
            // (terminal-tab, as often as it's given: a tab more each, as New tab would)
            let more = self.scene_terminal_tabs;
            if let Some(view) = self.terminal.clone() {
                for _ in 0..more {
                    view.update(cx, |v, cx| v.tab(None, cx));
                }
            }
            if let Some(term) = self.terminal.as_ref().and_then(|v| v.read(cx).pane.read(cx).current())
                && !text.is_empty()
            {
                let _ = term.update(cx, |t, _| t.type_bytes(format!("{text}\r").as_bytes()));
            }
        }
        // (the menu-cycle scene, C-13: once the chat's drawn, each menu opened a frame and closed the next, as clicks on
        // their buttons would, round after round; then how many and the longest frame said on stderr)
        if let Some((step, rounds, began, longest, last)) = self.scene_menu_cycle.as_mut()
            // (begun, it goes on a frame a step; a chat that never draws, begun 8 s on)
            && (began.is_some() || !self.shown.is_empty() || last.elapsed() > std::time::Duration::from_secs(8))
        {
            const MENUS: [Menu; 9] =
                [Menu::Main, Menu::Model, Menu::Effort, Menu::Mode, Menu::Account, Menu::Host, Menu::Hosts, Menu::Groups, Menu::Health];
            let now = std::time::Instant::now();
            if began.is_some() {
                *longest = (*longest).max(now - *last);
            }
            *last = now;
            let began = *began.get_or_insert(now);
            let total = MENUS.len() * 2 * *rounds;
            if *step < total {
                let menu = MENUS[(*step / 2) % MENUS.len()];
                *step += 1;
                self.toggle_menu(menu, cx);
                window.request_animation_frame();
            } else {
                let (rounds, longest) = (*rounds, *longest);
                self.scene_menu_cycle = None;
                eprintln!(
                    "baude: menus cycled: {} opened and closed {rounds} times over in {} ms, longest frame {} ms, a menu left open: {}",
                    MENUS.len(),
                    began.elapsed().as_millis(),
                    longest.as_millis(),
                    self.menu.is_some()
                );
            }
        }
        // (claude's questions' forms, for the cards that show them)
        self.make_question_forms(window, cx);
        // (the drag scene: a drag between two points, 7 s after the chat's drawn; what ⌘C would copy said once drawn)
        if let Some((from, to, since)) = self.scene_drag.as_mut()
            && !self.shown.is_empty()
        {
            let (from, to) = (*from, *to);
            match since {
                None => *since = Some(std::time::Instant::now()),
                Some(at) if at.elapsed() > std::time::Duration::from_secs(7) && self.chat_sel.is_none() => {
                    if from == to {
                        gpui_kit::text::ask_word_at(window.window_handle().window_id(), from, false);
                    } else {
                        self.chat_select_between(from, to, cx);
                    }
                }
                Some(at) if self.chat_sel.is_some() && (!gpui_kit::text::shared_pieces(window.window_handle().window_id()).is_empty() || at.elapsed() > std::time::Duration::from_secs(12)) => {
                    eprintln!("baude: selected {:?}", self.chat_sel_text(cx).unwrap_or_default());
                    self.scene_drag = None;
                }
                Some(_) => {}
            }
            window.request_animation_frame();
        }
        // (the select-all scene: ⌘A once the chat's drawn, then what ⌘C would copy said on stderr)
        if let Some(since) = self.scene_select_all.as_mut()
            && !self.shown.is_empty()
        {
            match since {
                None => {
                    *since = Some(std::time::Instant::now());
                    self.chat_select_all(cx);
                }
                // (once what's selected has been drawn: what's copied is what's shaded)
                Some(at)
                    if (at.elapsed() > std::time::Duration::from_secs(2) && !gpui_kit::text::shared_pieces(window.window_handle().window_id()).is_empty())
                        || at.elapsed() > std::time::Duration::from_secs(10) =>
                {
                    eprintln!("baude: selected {:?}", self.chat_sel_text(cx).unwrap_or_default());
                    self.scene_select_all = None;
                }
                Some(_) => window.request_animation_frame(),
            }
        }
        // (the new-window scene: ⌘N, as pressed)
        if std::mem::take(&mut self.scene_new_window) {
            self.on_new_window(&super::main_menu::NewWindow, window, cx);
        }
        // (the attach:PATH scene: once the chat's box is its host's, files attached as the box's + would)
        if !self.scene_attach.is_empty() && (self.view.selected_chat.is_none() || self.host_draft_open()) {
            let paths = std::mem::take(&mut self.scene_attach);
            self.attach_paths(paths, cx);
        }
        // (the type:TEXT scene: once the chat's box is its host's, filled as typing would fill it; say:TEXT, then sent)
        if self.host_draft_open()
            && self.scene_type.is_some()
            && self.scene_type_since.get_or_insert_with(std::time::Instant::now).elapsed() > std::time::Duration::from_secs(3)
            && let Some(text) = self.scene_type.take()
        {
            let composer = self.composer.clone();
            composer.update(cx, |input, cx| input.set_value(text, window, cx));
            if self.scene_say {
                self.send(window, cx);
            }
        } else if self.scene_type.is_some() {
            window.request_animation_frame();
        }
        let overlays = self.area_overlays(window, cx);
        let capture = self.area.feedback.capturing.then(|| {
            let look = super::prefs_kit::Look::of(cx);
            self.capture_bar(look, cx)
        });
        if self.menu == Some(Menu::Main) {
            let entries = self.main_menu_entries(window, cx);
            *self.main_entries.borrow_mut() = Some(entries);
        }
        let theme = cx.theme().clone();
        self.deal_presents();
        let skin = self.skin.clone();
        skin.set_dark(theme.mode.is_dark());
        let metrics = Metrics::of(&self.package).with_text_scale(&self.area.settings);
        let scened = skin.scened();
        // (the chat's well kept 8 under the bar only where the bar's a colour of its own: owner, 2026-12-17)
        // (a scene's: the bar is the scene itself and the chat a pane of glass floating over it, as the sidebar's is,
        // both kept off the bar alike)
        let top_gap = if skin.scened() || header_apart(&skin, theme.background) { 8. } else { 0. };
        // (a theme's ui font; its label font is only for the presents' tags)
        let ui_font = skin.font("ui").unwrap_or(theme.font_family.clone());
        if self.quad_scene.is_some() && self.frame.local.is_some(){
            let scene=self.quad_scene.take().unwrap();
            if scene == "frame-meta" {
                if let Err(e) = self.open_frame("terminal", None, window, cx) { eprintln!("Frame: {e}"); }
            } else if let Err(e) = self.toggle_quad(Some(&scene), window, cx) {
                eprintln!("Quad: {e}");
            }
        }
        // (a restart's panes opened again, as their chats and hosts come)
        if self.restoring.is_some() {
            self.restore_panes(window, cx);
        }
        // (split-main:VIEW:SIDE, a chat pane's chat after: split-main:chat:right:CHAT; waits for the chat to be listed)
        if let Some(spec) = self.split_scene.clone().filter(|_| self.frame.local.is_some()) {
            let mut parts = spec.splitn(3, ':');
            let (view, side, named) = (parts.next().unwrap_or("terminal"), parts.next().unwrap_or("right"), parts.next());
            let chat = (view == "chat").then(|| self.chat_named(named).ok()).flatten();
            if view != "chat" || chat.is_some() {
                self.split_scene = None;
                if let Err(e) = self.split_pane("chat", view, side, chat, true, window, cx) {
                    eprintln!("split-main: {e}");
                }
            }
        }
        if !self.tool_scenes.is_empty() && self.frame.local.is_some() && self.network.read(|app| app.hosts.remotes.values().any(|r| !r.chats.is_empty())) {
            let calls = std::mem::take(&mut self.tool_scenes);
            self.meta_tools_run(calls, cx);
        }
        self.sidebar_room = self.room_for_sidebar(f32::from(window.viewport_size().width));
        // (before the header, which has the bar's start in it once none of the left bar's drawn)
        let sidebar_shown = self.sidebar_moves(window);
        let header = self.quad_header(cx).unwrap_or_else(||self.header(&skin, metrics, window.is_fullscreen(), cx).into_any_element());
        let sidebar = sidebar_shown.then(|| {
            let bar = self.sidebar_view(&skin, metrics, cx);
            match self.sidebar_slide {
                None => bar.into_any_element(),
                // (sliding, it goes past the window's left edge whole, its right edge the chat's)
                Some(_) => div()
                    .relative()
                    .flex_shrink_0()
                    .h_full()
                    .w(px(self.sidebar_drawn()))
                    .overflow_hidden()
                    .child(row().absolute().top_0().bottom_0().right_0().items_stretch().child(bar))
                    .into_any_element(),
            }
        });
        self.show_scene(metrics, top_gap, window, cx);
        // (the Inbox in the chat's place while it's open)
        // (each as narrow as the chat's room, never wider under the right panel: min_w_0)
        // (a file asked to be shown as code (a link, the Files page, Signal): its tab, whatever's in front now)
        self.take_code_wanted(window, cx);
        let body = if let Some(aside) = self.aside {
            self.aside_page(aside, &skin, metrics, window, cx).min_w_0()
        } else if self.view.inbox_open {
            div().flex().flex_1().min_h_0().min_w_0().child(self.inbox_page(window, cx))
        } else {
            // (the main area's tabs (main_tabs.rs): their bar while there's more than the chat; the chat's own well
            // (the active one if it's that, else drawn as the others are: wells.rs) while its tab's in front, else the
            // tab's page in its place)
            let bar = self.tab_bar(cx);
            let page = match self.tab_page(window, cx) {
                Some(page) => page,
                None => self.draw_well(super::wells::MAIN, window, cx).into_any_element(),
            };
            div().flex().flex_col().flex_1().min_h_0().min_w_0().children(bar).child(div().flex().flex_1().min_h_0().min_w_0().child(page))
        };
        self.probe_frame(window, cx);
        // (Memory's and Shared's text at the chat's size and zoom (⌘ + − 0), not their own: owner, 2026-12-14)
        {
            use client_core::prefs::GeneralSettings;
            let zoom = self.scene_zoom.unwrap_or_else(|| self.area.settings.zoom()) as f32;
            let body = metrics.zoomed(zoom).body;
            for pane in [self.shared.clone(), self.side.memory.pane.clone()].into_iter().flatten() {
                pane.update(cx, |p, cx| p.set_body(body, cx));
            }
        }
        // (the width the panel shares with the chat: the window less the sessions sidebar and the edges)
        let whole = f32::from(window.viewport_size().width);
        let split = whole - self.left_edge() - 8.;
        let panel = self.side_panel_column(split, &skin, metrics, window, cx);
        // (a click outside an open menu closes it; the menu itself hangs from its button)
        let docker = self.docker_view(window, cx);
        // (the databases scene's ask, once its cards are in)
        if self.db_scene.is_some() && self.res_views.databases.as_ref().is_some_and(|d| d.has_cards())
            && let Some(ask) = self.db_scene.take()
        {
            self.databases_scene(&ask, window, cx);
        }
        let databases = self.databases_view(window, cx);
        let kube = self.kube_view(window, cx);
        let dismiss = self.menu.map(|_| {
            div()
                .id("dismiss-menu")
                .absolute()
                .inset_0()
                .cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                    this.menu = None;
                    cx.notify();
                }))
        });
        // (a skin without gutters (Claude's): the chat edge to edge, no margin round it)
        let gutter = if skin.look.gutterless { 0. } else { 8. };
        let chat = column()
            .flex_1()
            .min_w_0()
            // (as far from the bar above as from the window's foot below where the bar's a colour of its own (IceWM's
            // well butted on its title bar); flush under a bar the window's own colour, as the default's: owner,
            // 2026-12-17; no gutters, none)
            .pt(px(if self.quad.is_some() || skin.look.gutterless { 0. } else { top_gap }))
            // (no gutters: no card round the chat, but its composer clear of the window's foot (and of its right
            // edge with the panel shut), as claude.ai's floats)
            .pb(px(if self.quad.is_some() { 0. } else if skin.look.gutterless { 16. } else { gutter }))
            // (the left bar shut: the chat 8 px from the window's left edge, as it is from the right with the panel
            // shut (BaudeInternal#702), not against it)
            .pl(px(if self.quad.is_some() { 0. } else { (gutter - self.sidebar_drawn()).max(0.) }))
            .pr(px(if panel.is_some() || self.quad.is_some() { 0. } else if skin.look.gutterless { 16. } else { gutter }))
            .child(body);
        let drawer = (self.voice.drawer && self.voice.drawer_frame.is_none()
            && self.aside != Some(super::Aside::Meta)).then(|| self.meta_drawer(window, cx));
        // (a sidebar the window's whole height (the skin's): beside the bar and what's under it, not under the bar)
        let full = self.sidebar_full(&skin);
        let (sidebar, beside) = if full { (None, sidebar) } else { (sidebar, None) };
        let main = match self.quad {
            Some(_) => self.quad_view(chat.into_any_element(), window, cx),
            None => chat.into_any_element(),
        };
        let workspace = div().flex().flex_row().flex_1().min_h_0().min_w_0().children(sidebar).child(main).children(panel);
        // (someone using the window: an automatic update's restart waits a minute after)
        super::app_update::counting_use(Self::panel_frame_listeners(div(), cx))
            // (the root tracked: what has the focus is under it, or it's given back (focus_drawn))
            .track_focus(&self.root_focus)
            // (a click on GPUI's own: its keys back from a native page that had them)
            .capture_any_mouse_down(|_, window, _| frontend_gpui::keys_to_gpui(window))
            .relative()
            .size_full()
            .overflow_hidden()
            .when(!scened, |el| el.bg(theme.background))
            .text_color(theme.foreground)
            .font_family(ui_font)
            .text_size(px(metrics.body))
            .children(match self.scene_frame.clone() {
                // (the pointer over it, where nothing of the window's own is, picks its presents: Shell::scene_at)
                Some(frame) => Some(
                    div()
                        .id("scene")
                        .absolute()
                        .inset_0()
                        .when(self.scene_hovered.is_some(), |el| el.cursor_pointer())
                        .on_mouse_move(cx.listener(|this, event: &gpui::MouseMoveEvent, _, _| {
                            this.scene_pointer(event.position)
                        }))
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, event: &gpui::MouseDownEvent, _, _| {
                                this.scene_press(event.position)
                            }),
                        )
                        .on_mouse_up(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.scene_release()),
                        )
                        // (let go over the window's own: the string's dropped all the same)
                        .on_mouse_up_out(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _: &gpui::MouseUpEvent, _, _| this.scene_release()),
                        )
                        .child(img(frame).size_full().object_fit(gpui::ObjectFit::Fill)),
                ),
                None => skin.backdrop().map(|el| el.id("scene")),
            })
            .child(
                row()
                    .absolute()
                    .inset_0()
                    .children(beside)
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(header)
                            .child(workspace)
                            .children(drawer)
                            .children(capture),
                    ),
            )
            .children(dismiss)
            .children(self.terminal.clone().filter(|t| t.read(cx).over_window()))
            .children(docker)
            .children(kube)
            .children(databases)
            .children(self.lightbox_view(false, window, cx))
            .children(self.row_menu_view(window))
            .children(self.scene_voice_widget.as_deref().map(|w| super::voice_widget::scene_card(w, self, cx)))
            .children(super::side_panel::signal::overlay(self, window, cx))
            .children(overlays)
            .when(self.pick_frame,|el|el.child(self.frame_picker(cx)))
            .children(self.pane_picker.map(|_| self.pane_picker_view(cx)))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_open_find))
            // (the main area's tabs' keys: not under a dialog or a sheet, and on when there's nothing for them to do)
            .on_action(cx.listener(|this, _: &super::main_menu::CloseTab, window, cx| {
                if this.dialog_up(window, cx) || !this.close_current_tab(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &super::main_menu::ToggleMeta, window, cx| {
                if this.dialog_up(window, cx) {
                    cx.propagate();
                } else {
                    this.toggle_meta(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &super::main_menu::TabBack, window, cx| {
                if this.dialog_up(window, cx) || !this.tabs_go(-1, window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &super::main_menu::TabForward, window, cx| {
                if this.dialog_up(window, cx) || !this.tabs_go(1, window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &super::main_menu::TabUp, window, cx| {
                if this.dialog_up(window, cx) || !this.go_up(cx) {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(Self::on_zoom_in))
            .on_action(cx.listener(Self::on_zoom_out))
            .on_action(cx.listener(Self::on_zoom_reset))
            .on_action(cx.listener(Self::on_open_palette))
            .on_action(cx.listener(Self::on_open_transcript_search))
            .on_action(cx.listener(|this, _: &super::main_menu::OpenPanePicker, window, cx| {
                this.pane_picker = Some(0);
                // (its keys the window's: ↑ ↓ Enter, a kind's first letter)
                this.root_focus.focus(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(Self::on_new_window))
            .on_action(cx.listener(Self::on_new_session))
            .on_action(cx.listener(Self::on_send_feedback))
            .on_action(cx.listener(Self::on_maximise))
            .key_context("BaudeShell")
            // (a mouse press or a key in this window: its own page state read by what it does)
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                super::side_panel::signal::enter(cx.entity_id());
                this.press_began(window, cx);
            }))
            .child(Self::hears_presses_end(cx.entity().downgrade()))
            .capture_action(cx.listener(|this, _: &gpui_kit::actions::Cancel, _, cx| {
                if this.escape_spent {
                    cx.stop_propagation();
                }
            }))
            .capture_key_up(cx.listener(|this,ev:&gpui::KeyUpEvent,_,cx|{
                this.escape_spent = false;
                this.voice_key_up(ev, cx);
            }))
            .capture_key_down(cx.listener(|this,ev:&gpui::KeyDownEvent,window,cx|{
                super::side_panel::signal::enter(cx.entity_id());
                this.pressed_from = None;
                let key=&ev.keystroke;
                // Leave Escape to the focused view first. In particular a lightbox
                // restores focus to the composer while it is still closing.
                if key.key == "escape" && (ev.is_held || this.dialog_up(window, cx)) { return; }
                if this.pane_picker.is_some() && this.pane_picker_key(&key.key, key.modifiers, window, cx) { cx.stop_propagation(); return; }
                if this.voice_key_down(ev, window, cx) { return; }
                if key.key=="n" && key.modifiers.platform && key.modifiers.shift {this.pick_frame=true;cx.stop_propagation();cx.notify();return}
                if key.key=="/" && (key.modifiers.control || key.modifiers.platform) {
                    this.voice.drawer = !this.voice.drawer || this.voice.drawer_frame.take().is_some();
                    if this.voice.drawer{
                        this.meta_refresh(cx);
                        this.meta.input.update(cx,|i,cx|i.focus(window,cx));
                    }else{this.composer.update(cx,|i,cx|i.focus(window,cx));}
                    cx.stop_propagation();cx.notify()
                }
            }))
            .on_action(
                cx.listener(|this, _: &super::main_menu::DialogTab, window, cx| {
                    this.dialog_tab(true, window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &super::main_menu::DialogTabBack, window, cx| {
                    this.dialog_tab(false, window, cx)
                }),
            )
            // (Esc leaves what's open over the window, as a libadwaita dialog's close does)
            // (⌘C / Ctrl+C: the chat's selection copied, if there's one; else what has the focus copies)
            .capture_action(cx.listener(|this, _: &gpui_kit::input::Copy, window, cx| {
                // (the chat focused, or the box with nothing of its own selected)
                // (or Meta's page, its own box with nothing of its own selected)
                let meta = this.aside == Some(super::Aside::Meta) && !this.meta.input.read(cx).has_selection();
                let chat = this.chat_focus.contains_focused(window, cx) || meta;
                let boxed = gpui::Focusable::focus_handle(this.composer.read(cx), cx).is_focused(window) && !this.composer.read(cx).has_selection();
                if this.inbox_copy(window, cx) || ((!this.view.inbox_open || meta) && (chat || boxed) && this.chat_sel_copy(cx)) {
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &super::main_menu::SelectChat, window, cx| { if !this.inbox_select_all(window, cx) { this.chat_select_all(cx); } }))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    if !ev.is_held && !this.dialog_up(window, cx)
                        && this.escape_shell(ev.keystroke.modifiers, window, cx)
                    {
                        cx.stop_propagation();
                        cx.notify();
                    }
                } else if ev.keystroke.key == "enter"
                    && ev.keystroke.modifiers.secondary(cx)
                    && !this.area.overlays.is_empty()
                {
                    this.press_main(window, cx);
                } else if ev.keystroke.key == "enter" && !ev.is_held && !ev.keystroke.modifiers.modified() {
                    this.press_default(window, cx);
                }
            }))
            // (gpui-kit's dialogs over it: a Markdown file shown rendered (markdown_file), drawn with the rest)
            .children(gpui_kit::Root::render_dialog_layer(window, cx))
            // (a picture opened from one of them: over it)
            .children(self.lightbox_view(true, window, cx))
    }
}

/// el, its width kept in into as it's laid out (the header's ends, for the title to keep clear of); the window drawn
/// again when it changes.
fn measured(el: impl IntoElement, into: std::rc::Rc<std::cell::Cell<f32>>) -> Div {
    div().relative().h_full().flex().items_center().child(el).child(track(into))
}

/// Over its parent, its width kept in into as it's laid out; the window drawn again when it changes.
fn track(into: std::rc::Rc<std::cell::Cell<f32>>) -> impl IntoElement {
    gpui::canvas(
        move |bounds, window, _| {
            let w = f32::from(bounds.size.width);
            if (into.get() - w).abs() > 0.5 {
                into.set(w);
                window.refresh();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// What a chat block's Markdown views are kept by: its kind and its first words (a reply still coming keeps them as it
/// grows), the same wherever in the list it's moved to.
pub(super) fn block_key(block: &ChatBlock) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(block).hash(&mut h);
    match block {
        // Sender headers often exceed the prefix used for streaming replies.
        // Include the words so a later message cannot inherit Show more.
        ChatBlock::User(t) if t.starts_with("<baude-sender") => t.hash(&mut h),
        ChatBlock::User(t) | ChatBlock::StartPrompt { text: t, .. } | ChatBlock::Reply(t) | ChatBlock::Thinking(t) | ChatBlock::ApiError(t) => {
            t.chars().take(80).collect::<String>().hash(&mut h)
        }
        ChatBlock::Tool(t) => t.id.hash(&mut h),
        ChatBlock::Tools(run) => run.calls().next().map(|c| c.id.clone()).hash(&mut h),
        ChatBlock::Fold { title, text } => (title, text.chars().take(80).collect::<String>()).hash(&mut h),
        _ => {}
    }
    h.finish() as usize
}

/// Each block's key, one saying what another nearer the end says told apart by how many do, counted from the end (an
/// older page in front doesn't move it).
pub(super) fn block_keys(blocks: &[std::sync::Arc<ChatBlock>]) -> Vec<usize> {
    let mut seen: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut keys = vec![0usize; blocks.len()];
    for (i, block) in blocks.iter().enumerate().rev() {
        let base = block_key(block);
        let n = seen.entry(base).or_default();
        keys[i] = base ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        *n += 1;
    }
    keys
}

#[test]
fn sender_expansion_distinguishes_messages_with_the_same_header() {
    let header = format!("<baude-sender kind=\"chat\">{} </baude-sender>", "x".repeat(90));
    let first = ChatBlock::User(format!("{header}\n\nFirst message"));
    let next = ChatBlock::User(format!("{header}\n\nNext message"));
    assert_ne!(block_key(&first), block_key(&next));
}

/// A button with its menu hanging under it when open: from its left edge, or (right) its right edge.
fn hang(trigger: impl IntoElement, menu: Option<AnyElement>) -> Div {
    div().relative().child(trigger).children(menu.map(|menu| {
        // (centred under it, its tail pointing up at it, as GTK's popovers are; kept on the window, the tail still at
        // the button)
        div()
            .absolute()
            .top_full()
            .left_0()
            .right_0()
            .mt(px(TAIL_GAP))
            .flex()
            .flex_col()
            .items_center()
            // (the tail takes its clicks: one on it isn't a click out of the menu onto the chat under it)
            .child(deferred(div().id("hung-tail").occlude().child(tail())).with_priority(2))
            // (anchored from the button's middle: an anchored element lays itself out absolutely, so its parent's
            // centring doesn't move it)
            .child(
                div().absolute().top_0().left(gpui::relative(0.5)).child(
                    deferred(
                        anchored()
                            .anchor(Anchor::TopCenter)
                            .snap_to_window_with_margin(px(8.))
                            // (over the scene: what's under it isn't the scene's to pick)
                            .child(div().id("hung-menu").pt(px(TAIL_H - 1.)).picks_on_release().child(menu)),
                    )
                    .with_priority(1),
                ),
            )
    }))
}

/// A popover's tail: as wide, as tall, and how far below its button it starts.
const TAIL_W: f32 = 16.;
const TAIL_H: f32 = 8.;
const TAIL_GAP: f32 = 2.;

/// The tail over a hung menu (GtkPopover's arrow): the menu's fill, no outline (as GTK's popovers have none), one shape
/// with the list under it.
fn tail() -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        |bounds, _, window, cx| {
            let fill = cx.theme().popover;
            let o = bounds.origin;
            let mut b = gpui::PathBuilder::fill();
            b.move_to(o + gpui::point(px(0.), px(TAIL_H)));
            b.line_to(o + gpui::point(px(TAIL_W / 2.), px(0.)));
            b.line_to(o + gpui::point(px(TAIL_W), px(TAIL_H)));
            b.close();
            if let Ok(p) = b.build() {
                window.paint_path(p, fill);
            }
        },
    )
    .w(px(TAIL_W))
    .h(px(TAIL_H))
}

impl Shell {
    /// What the window shows, told to the theme's
    /// scene: the shot (home while the chat's empty, else chat), the stage (the chat's area) and the glass over
    /// the scene (the sidebar whole; the chat, or on an empty one the box you write in; the side panel's page), and
    /// the sidebar's top chats (14 at most) for its presents.
    fn show_scene(&mut self, metrics: Metrics, top_gap: f32, window: &Window, cx: &gpui::App) {
        let panel_w = self.panel_width_now();
        let left_edge = self.left_edge();
        let still = cx.reduce_motion();
        let sidebar_w = self.sidebar_shown().then(|| self.sidebar_drawn());
let sidebar_full = self.sidebar_full(&self.skin.clone());
                let Some(backdrop) = self.backdrop.as_mut() else {
            return;
        };
        let size = window.viewport_size();
        let (w, h) = (f32::from(size.width), f32::from(size.height));
        let rect = |x: f32, y: f32, width: f32, height: f32| baude_scene::Rect {
            x,
            y,
            width,
            height,
        };
        let left = left_edge;
        let panel = panel_w > 0.;
        // (the chat column's own padding (view's render): no gutters, flush at the top and 16 clear of the foot and,
        // the panel shut, of the right edge)
        let skin = self.skin.clone();
        let gutterless = skin.look.gutterless;
        let (top_gap, foot) = if gutterless { (0., 16.) } else { (top_gap, 8.) };
        let right = if panel { panel_w } else if gutterless { 16. } else { 8. };
        // (where the chat's well is: top_gap under the bar, 8 above the window's foot)
        let stage = rect(
            left,
            metrics.bar + top_gap,
            (w - left - right).max(1.),
            (h - metrics.bar - top_gap - foot).max(1.),
        );
        let home = self.history.blocks.is_empty();
        let shot = if home {
            baude_scene::Shot::Home
        } else {
            baude_scene::Shot::Chat
        };
        let mut frost = Vec::new();
        // (a skin that draws the chats on cards of their own stands them on the scene itself, as GTK's: the column
        // frosted whole was a slab behind them)
        if let Some(sidebar_w) = sidebar_w.filter(|_| !self.skin.look.paper()) {
            frost.push(baude_scene::Pane {
                // (a full-height sidebar's from the window's top, beside the bar)
                rect: {
                    let top = if sidebar_full { 0. } else { metrics.bar };
                    rect(0., top, sidebar_w, h - top)
                },
                radius: 0.,
            });
        }
        self.scene_open = None;
        if home {
            // (the composer and its status line, at the stage's foot)
            let composer = rect(
                stage.x + 10.,
                stage.y + stage.height - 74.,
                stage.width - 20.,
                74.,
            );
            self.scene_open = Some((stage, composer));
            let composer = rect(composer.x, composer.y, composer.width, 46.);
            frost.push(baude_scene::Pane {
                rect: composer,
                radius: metrics.composer,
            });
        } else {
            frost.push(baude_scene::Pane {
                rect: stage,
                radius: 4.,
            });
        }
        if panel {
            frost.push(frontend_gpui::side_pages::frost(w, h, metrics.bar, panel_w));
        }
        let items = self
            .frame
            .groups
            .iter()
            .flat_map(|group| group.rows.iter().map(move |row| ((group.bots && row.depth == 0) || row.bot_row(), &row.chat)))
            // (not a New session's grey row: no present of its own)
            .filter(|(_, chat)| !chat.id.is_empty())
            .take(14)
            .map(|(bot, session)| baude_scene::Item {
                key: session.id.clone(),
                label: desktop::chat_title(session),
                kind: if bot { "bot" } else { "chat" }.into(),
            })
            .collect();
        backdrop.show(super::scene::View {
            still,
            size: (w.round() as u32, h.round() as u32),
            shot,
            stage: Some(stage),
            frost,
            items,
        });
    }

    // Release cancels the timer. Check the pointer against the button itself because GPUI suppresses hover while pressed.
    fn begin_host_press(&mut self, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.host_for_new();
        self.host_press = Some(cx.spawn_in(window, async move |weak, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            let _ = weak.update_in(cx, |this, window, cx| {
                let inside = frontend_gpui::snapshot::in_front(window) && this.host_button_bounds.get()
                    .is_some_and(|b| b.contains(&window.mouse_position()));
                if (inside || this.scene_host_hold) && this.sidebar && key == this.host_for_new() {
                    this.menu = None;
                    this.show_host_actions(at, window, cx);
                }
            });
        }));
    }

    fn show_host_actions(&mut self, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::menu::PopupMenuItem;
        if self.menu == Some(Menu::Host) { return; }
        self.menu = None;
        self.host_list_closed(window, cx);
        let sample = self.scene_host_hold;
        let (shell, network, key, runtime) = (cx.entity().downgrade(), self.network.clone(), self.host_for_new(), self.runtime.clone());
        let on = self.host_button_bounds.get();
        self.show_popup(at, on, window, cx, move |menu, _, _| {
            let other = if sample { Some((String::new(), false, "Studio".to_owned())) } else { key.clone().and_then(|key| {
                network.read(|app| app.hosts.remotes.get(&key).filter(|r| !r.is_local()).map(|r| (key.clone(), r.deactivated, r.label().unwrap_or(&r.key).to_owned())))
            }) };
            let menu = match other {
                Some((key, deactivated, name)) => {
                    let (shell, network, runtime) = (shell.clone(), network.clone(), runtime.clone());
                    menu.item(PopupMenuItem::new(say(if deactivated { "hosts.activate" } else { "hosts.deactivate" }, &[])).on_click(move |_, _, cx| {
                        if sample { return; }
                        // Another window may have changed the host since the menu opened.
                        if !network.read(|app| app.hosts.remotes.get(&key)
                            .is_some_and(|r| !r.is_local() && r.deactivated == deactivated)) {
                            return;
                        }
                        let _inside = runtime.enter();
                        network.deactivate(&key, !deactivated);
                        let said = if deactivated { "hosts.now_activated" } else { "hosts.now_deactivated" };
                        let _ = shell.update(cx, |this, cx| this.toast(say(said, &[("host", name.as_str().into())]), cx));
                    }))
                    .separator()
                }
                None => menu,
            };
            let shell = shell.clone();
            menu.item(PopupMenuItem::new(say("sidebar.add_host", &[])).on_click(move |_, window, cx| {
                let _ = shell.update(cx, |this, cx| this.ask_add_host(window, cx));
            }))
        });
    }

    fn toggle_menu(&mut self, menu: Menu, cx: &mut Context<Self>) {
        // (one host list open at a time: the Inbox's filter's closed as a menu opens)
        self.inbox_inputs.filter_open = None;
        // (the press that closed it, outside it, was on its own button: closed it stays, not opened again)
        if self.menu != Some(menu)
            && self.menu_closed.take().is_some_and(|(m, at)| m == menu && at.elapsed() < std::time::Duration::from_millis(250))
        {
            return cx.notify();
        }
        self.menu = if self.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        // (☰'s host list doesn't outlive ☰)
        if self.menu != Some(Menu::Main) && self.area.drop.as_deref().is_some_and(|d| d.starts_with("family-")) {
            self.area.drop = None;
        }
        cx.notify();
    }

    /// The chat's model as the header shows it: its own, the draft's choice, else its host's default.
    /// A new chat's mode, not the last one's: Codex's manual, else auto.
    /// The health light's list opened: an OOM kill's report shown, so its host lets it go.
    fn health_seen(&mut self, _cx: &mut Context<Self>) {
        use client_core::wire::types::HealthItemKind;
        let oom = self.frame.local_health.as_ref().is_some_and(|(_, h)| h.items.iter().any(|i| i.kind == HealthItemKind::Oom));
        let Some(client) = self.frame.local.clone().filter(|_| oom).and_then(|key| self.network.client(&key)) else { return };
        let message = client_core::wire::types::HealthSeen { op: Default::default(), req: None, trace: None, kind: Default::default() };
        let _ = self.runtime.spawn(async move { client.send(&message).await });
    }

    /// Context windows are keyed by the requested model, including the
    /// literal default, independently of the resolved catalog label.
    pub(super) fn requested_model(&self) -> Option<String> {
        self.current().map_or_else(|| self.draft_options.model.clone(), |chat| chat.model.clone().flatten())
    }

    fn header_options(&self) -> chat::ChatOptions {
        let mut options = self.draft_options.for_header(self.current(), self.frame.models.default.as_deref());
        // (one picked mid-turn, the chat's once that's over)
        if let Some((_, value)) = self.view.selected_chat.as_ref().and_then(|c| self.provider_moves.get(c)) {
            options.model = Some(value.clone());
        }
        options
    }

    pub(super) fn new_mode(&self) -> String {
        chat::default_mode(self.model_value().as_deref()).into()
    }

    pub(super) fn chat_mode(&self) -> String {
        self.header_options().mode_or_default()
    }

    fn provider_source(&self) -> Option<String> {
        self.provider_picker().map(|p| p.choices[p.picked].source.clone()).or_else(|| self.model_value())
    }

    pub(super) fn model_value(&self) -> Option<String> {
        self.header_options().model
    }

    /// The sidebar's the window's whole height, the header bar over the chat and side panel only: the skin's
    /// "sidebar": {"height": "full"}, while any of the sidebar's shown.
    pub(super) fn sidebar_full(&self, skin: &Skin) -> bool {
        skin.look.sidebar_full && self.sidebar_shown()
    }

    fn header(
        &self,
        skin: &Skin,
        metrics: Metrics,
        fullscreen: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let header_css = skin.css(&[FRAME, Node::new("headerbar", &[])]);
        // (over a scene the skin's header ink, else the package's)
        let header_ink = skin.header_ink().filter(|_| skin.scened()).or(header_css.color.map(hsla));
        let ink = header_ink.unwrap_or(theme.foreground);
        let title = if self.aside == Some(super::Aside::Meta) {
            say("meta_settings.title", &[])
        } else {
            self.current().or_else(|| self.chat_was()).map(desktop::chat_title).unwrap_or_else(|| say("sidebar.new_session", &[]))
        };
        let title: String = if title.chars().count() > 48 {
            title.chars().take(47).chain(['…']).collect()
        } else {
            title
        };
        let options = self.header_options();
        let model_value = &options.model;
        let provider = self.provider_picker();
        let choice = provider.as_ref().map(|p| &p.choices[p.picked]);
        let selected = choice
            .and_then(|c| self.frame.models.of_kind(&c.source, &c.kind))
            .or_else(|| self.frame.models.find(choice.map(|c| c.source.as_str()).or(model_value.as_deref())));
        let model_name = selected.map(|m| m.label.clone())
            .or_else(|| choice.map(|c| c.label.clone()))
            .or_else(|| model_value.as_deref().map(|value| self.frame.models.name(value)))
            .unwrap_or_default();
        // (what it's called where it runs, only on its button's hover)
        let model_slug = selected.map(|m| m.slug().to_owned()).or_else(|| model_value.as_deref().map(|v| client_core::models::slug(v).to_owned())).filter(|slug| !slug.is_empty());
        // (the model's own mark, as the picker shows it beside each: its family's; none known, Claude's)
        let model_icon = client_core::models::icon(model_value.as_deref().unwrap_or_default(), &model_name)
            .map(|i| super::prefs_kit::icon_path(&i))
            .unwrap_or_else(|| "baude/baude-claude-symbolic.svg".into());
        let effort = selected.and_then(|m| m.shown_effort(options.effort.as_deref()));
        let mode_label = chat::permission_mode_label(model_value.as_deref(), &options.mode_or_default())
            .unwrap_or_else(|| say("report.mode", &[]));
        let fast = self
            .current()
            .map(|chat| chat.fast == Some(true))
            .unwrap_or(self.draft_options.fast);
        let has_efforts = selected.is_some_and(|m| !m.efforts.is_empty());
        let local_items = self.frame.local_health.as_ref().map_or(0, |(_, h)| h.items.len());
        // (a daemon's restart kept paused after See Thread too: said in its list, never over the window)
        let wrong = self.frame.problems.len() + local_items + self.area.paused.len();
        let unhealthy = wrong > 0;
        let health_tip = if unhealthy {
            say(
                "health.tip_items",
                &[("n", wrong.into())],
            )
        } else {
            say("health.tip", &[])
        };
        let mut menu = self
            .menu
            .map(|open| (open, self.menu_view(open, cx).into_any_element()));
        let mut menu_for = |which: Menu| {
            menu.take_if(|(open, _)| *open == which)
                .map(|(_, element)| element)
        };
        let pressed = theme.foreground.opacity(0.1);
        // (the package's own CSS on the header's buttons, Aero's glossy pills: each as GTK's tree has it, its
        // classes and states, worn by a box that paints it; the button inside paints nothing)
        const HEADER: Node = Node::new("headerbar", &[]);
        const HANDLE: Node = Node::new("windowhandle", &[]);
        const START: Node = Node::new("box", &["start"]);
        const END: Node = Node::new("box", &["end"]);
        const CONTROLS: Node = Node::new("box", &[]);
        const TOGGLE: &[&str] = &["toggle", "image-button"];
        const CHECKED: &[&str] = &["checked"];
        let checked = |on: bool| -> &'static [&'static str] { if on { CHECKED } else { &[] } };
        let image_toggle = |classes: &'static [&'static str], on: bool| {
            Node::new("button", classes).with_states(checked(on))
        };
        let looks = |path: &[Node<'_>]| skin.look(path);
        let sidebar_look = looks(&[
            FRAME,
            HEADER,
            HANDLE,
            START,
            image_toggle(TOGGLE, self.sidebar),
        ]);
        let health_look = looks(&[
            FRAME,
            HEADER,
            HANDLE,
            START,
            Node::new("menubutton", &["flat"]),
            image_toggle(TOGGLE, self.menu == Some(Menu::Health)),
        ]);
        let fast_look = looks(&[
            FRAME,
            HEADER,
            HANDLE,
            END,
            CONTROLS,
            image_toggle(&["toggle", "image-button", "baude-fast"], fast),
        ]);
        let choice = |kind: &'static str, classes: &'static [&'static str], open: bool| {
            looks(&[
                FRAME,
                HEADER,
                HANDLE,
                END,
                CONTROLS,
                Node::new(kind, classes),
                Node::new("button", &["toggle"]).with_states(checked(open)),
            ])
        };
        let model_look = choice(
            "menubutton",
            &["choice", "model-picker"],
            self.menu == Some(Menu::Model),
        );
        let effort_look = choice("dropdown", &["choice"], self.menu == Some(Menu::Effort));
        let account_look = choice("dropdown", &["choice"], self.menu == Some(Menu::Account));
        // (the chat's subscription, where its host has more than one for its model: account_menu.rs)
        let account = self.account_picker(cx);
        let provider_look = choice("dropdown", &["choice"], self.menu == Some(Menu::Provider));
        let mode_look = choice("dropdown", &["choice"], self.menu == Some(Menu::Mode));
        let panel_look = looks(&[
            FRAME,
            HEADER,
            HANDLE,
            END,
            image_toggle(TOGGLE, self.view.side_panel_open),
        ]);
        let menu_look = looks(&[
            FRAME,
            HEADER,
            HANDLE,
            END,
            Node::new("menubutton", &[]),
            image_toggle(TOGGLE, self.menu == Some(Menu::Main)),
        ]);
        let button_ink = sidebar_look.rest.color.map(hsla).unwrap_or(ink);
        // (GTK's button: 24px tall inside 5px padding; an icon's square, a label's padded 10px)
        let clear = gpui_kit::button::ButtonCustomVariant::new(cx)
            .color(gpui::transparent_black())
            .hover(gpui::transparent_black())
            .active(gpui::transparent_black())
            .border(gpui::transparent_black())
            .foreground(button_ink);
        // (Adwaita's 34; a slimmer bar (a theme's gap.bar: IceWM's) its buttons 6 short of it)
        let size = (metrics.bar - 6.).min(34.);
        let icon_button = |id: &'static str| Button::new(id).custom(clear.clone()).size(px(size));
        let label_button =
            |id: &'static str| Button::new(id).custom(clear.clone()).h(px(size)).px(px(10.)).flex_shrink(1.).min_w_0();
        // (too narrow for all of it: the model by its mark alone, "Low" for "Low effort", and the title only what's left.
        // Reckoned from the words, not from what's drawn: that would change it back)
        let long = |text: &str| text.chars().count() as f32 * metrics.body * 0.55;
        let effort_name = effort.as_deref().map(chat::effort_label).unwrap_or_else(|| say("meta_settings.effort", &[]));
        let pickers = [provider.as_ref().map(|p| p.face()), account.as_ref().and_then(|p| p.choices.get(p.picked)).map(|c| c.label.clone()),
            Some(model_name.clone()), Some(effort_name.clone()), Some(mode_label.clone())];
        let wanted = pickers.iter().flatten().map(|words| long(words) + 46.).sum::<f32>() + 5. * 38. + long(&title).min(140.);
        let room = self.header_width.get() - self.header_left.get();
        let tight = room > 0. && room < wanted;
        let effort_name = if tight { effort_name.trim_end_matches(" effort").to_owned() } else { effort_name };
        let label_button = |id: &'static str| label_button(id).when(tight, |b| b.px(px(6.)));
        // (a picker's place: it gives way in a narrow bar, its words cut, never past its icons)
        let gives = |least: f32, el: gpui::Stateful<Div>, menu: Option<AnyElement>| {
            hang(el.flex_shrink(1.).min_w_0().w_full(), menu).flex_shrink(1.).min_w(px(least))
        };
        let words = |text: String| div().min_w_0().truncate().child(text);
        // (where the package paints none, GTK's flat header button: a shade while it's on)
        let plain = |look: &super::skin::CssLook, on: bool| !look.rest.has_background() && on;
        let wear = |id: &'static str, look: &super::skin::CssLook, on: bool, button: Button| {
            skin.wear(id, look, button)
                .rounded(theme.radius)
                .when(plain(look, on), |el| el.bg(pressed))
                .when(look.rest.radius.is_some(), |el| {
                    let [tl, tr, br, bl] = look.rest.radius.unwrap_or_default();
                    el.rounded_tl(px(tl))
                        .rounded_tr(px(tr))
                        .rounded_br(px(br))
                        .rounded_bl(px(bl))
                })
        };
        let ink_of = |look: &super::skin::CssLook| look.rest.color.map(hsla).unwrap_or(button_ink);
        let dropdown =
            |id: &'static str, look: &super::skin::CssLook, label: String, enabled: bool| {
                let ink = if enabled {
                    ink_of(look)
                } else {
                    ink_of(look).opacity(0.45)
                };
                label_button(id).child(
                    row()
                        .min_w_0()
                        .gap(px(6.))
                        .text_color(ink)
                        .child(words(label))
                        .child(tinted("adwaita/pan-down-symbolic.svg", ink)),
                )
            };
        let title_font = skin.font("title");
        let title_room = (title.chars().count() as f32 * metrics.body * 0.62).min(140.) + 16.;
        let (l, r) = (self.header_left.get(), self.header_right.get());
        let (title_left, title_right) = if self.header_width.get() - 2. * l.max(r) - 16. >= 160. {
            (l.max(r) + 8., l.max(r) + 8.)
        } else {
            (l + 8., r + 8.)
        };
        // (glided to there, eased (owner, 2026-12-13: maximising, it jumped from centred over what's between the ends to
        // centred over the window): a step each frame till it's there; the first measured bar taken as it is)
        let (title_left, title_right) = {
            let (now, width) = (std::time::Instant::now(), self.header_width.get());
            let (l, r) = match self.title_glide.get() {
                Some((cl, cr, was, at)) if was > 0. => {
                    let k = 1. - (-(now - at).as_secs_f32() * 16.).exp();
                    (cl + (title_left - cl) * k, cr + (title_right - cr) * k)
                }
                _ => (title_left, title_right),
            };
            let there = cx.reduce_motion() || ((l - title_left).abs() < 0.5 && (r - title_right).abs() < 0.5);
            let (l, r) = if there { (title_left, title_right) } else { (l, r) };
            self.title_glide.set(Some((l, r, width, now)));
            if !there && !self.title_gliding.replace(true) {
                let gliding = self.title_gliding.clone();
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                    gliding.set(false);
                    let _ = weak.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            (l, r)
        };
        // (on a Mac clear of the window's own close, minimise and zoom buttons, at the bar's left (TitleBar's
        // traffic_light_position): under them, the sidebar's toggle sat on them; full screen, they're hidden)
        // (the health light close to the sidebar's button: P951)
        let left = row()
            .gap(px(2.))
            .pl(px(frontend_gpui::header::start_inset(fullscreen)))
            .child(wear(
                "sidebar-toggle",
                &sidebar_look,
                self.sidebar,
                icon_button("sidebar-toggle-button")
                    .tooltip(say("window.sidebar_tip", &[]))
                    .child(
                        // (GTK's own icon, at its size: Lucide's was drawn smaller)
                        tinted("adwaita/sidebar-show-symbolic.svg", ink_of(&sidebar_look)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            ))
            .child(hang(
                wear(
                    "health-light",
                    &health_look,
                    false,
                    icon_button("health-light-button")
                        .tooltip(health_tip)
                        .child(tinted(
                            if unhealthy {
                                "adwaita/dialog-warning-symbolic.svg"
                            } else {
                                "adwaita/document-open-recent-symbolic.svg"
                            },
                            // (in the bar's ink, as GTK's: the icon says something's wrong, not a colour)
                            ink_of(&health_look),
                        ))
                        .opens_on_press(self.menu == Some(Menu::Health), cx.listener(|this, _, _, cx| {
                            this.toggle_menu(Menu::Health, cx);
                            if this.menu == Some(Menu::Health) {
                                this.opened_health = this.frame.local_health.clone();
                                if !this.scene_health {
                                    this.health_seen(cx);
                                }
                            }
                        })),
                ),
                menu_for(Menu::Health),
            ));
        let right = row()
            .min_w_0()
            .gap(px(if tight { 2. } else { 4. }))
            .pr(px(4.))
            .when_some(provider, |el, picker| {
                let enabled = picker.choices.len() > 1;
                let tip = if enabled { "chat_header.provider_tip" } else { "chat_header.provider_tip_only" };
                el.child(gives(
                42.,
                    wear("provider", &provider_look, false,
                        dropdown("provider-button", &provider_look, picker.face(), enabled)
                            .tooltip(say(tip, &[]))
                            .when(enabled, |b| b.cursor_pointer().opens_on_press(self.menu == Some(Menu::Provider), cx.listener(|this, _, _, cx| {
                                this.toggle_menu(Menu::Provider, cx)
                            })))),
                    menu_for(Menu::Provider),
                ))
            })
            .when_some(account, |el, picker| {
                let label = picker.choices.get(picker.picked).map(|c| c.label.clone()).unwrap_or_default();
                el.child(gives(
                42.,
                    wear(
                        "account",
                        &account_look,
                        false,
                        dropdown("account-button", &account_look, label, true)
                            .tooltip(say("subscriptions.account_tip", &[]))
                            .cursor_pointer()
                            .opens_on_press(self.menu == Some(Menu::Account), cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Account, cx))),
                    ),
                    menu_for(Menu::Account),
                ))
            })
            // (close to the model it's for, after where that runs: P951)
            .when(selected.is_some_and(|m| m.fast) || fast, |el| {
                el.child(div().mr(px(-2.)).child(wear(
                    "fast",
                    &fast_look,
                    false,
                    icon_button("fast-button")
                        .tooltip(say(if model_value.as_deref().is_some_and(|m| m.starts_with("codex/")) {
                            "chat_header.codex_fast_tip"
                        } else {
                            "chat_header.fast_tip"
                        }, &[]))
                        .child(tinted(
                            "baude/baude-fast-symbolic.svg",
                            if fast {
                                theme.warning
                            } else {
                                ink_of(&fast_look)
                            },
                        ))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.setting(ChatSetting::Fast(!fast), cx)
                        })),
                )))
            })
            .child(gives(
                if tight { 50. } else { 64. },
                wear(
                    "model",
                    &model_look,
                    false,
                    label_button("model-button")
                        .tooltip(model_slug.unwrap_or_else(|| say("common.model", &[])))
                        .child(
                            row()
                                .min_w_0()
                                .gap(px(6.))
                                .text_color(ink_of(&model_look))
                                .when(!model_name.is_empty(), |el| {
                                    el.child(svg().path(model_icon).size(px(16.)).flex_shrink_0().text_color(ink_of(&model_look)))
                                })
                                .when(!tight, |el| el.child(words(model_name)))
                                .child(tinted(
                                    "adwaita/pan-down-symbolic.svg",
                                    ink_of(&model_look),
                                )),
                        )
                        .cursor_pointer().opens_on_press(self.menu == Some(Menu::Model), cx.listener(|this, _, window, cx| {
                            this.toggle_menu(Menu::Model, cx);
                            if this.menu == Some(Menu::Model) {
                                this.model_search.update(cx, |input, cx| {
                                    input.set_value("", window, cx);
                                    input.focus(window, cx);
                                });
                            }
                        })),
                ),
                menu_for(Menu::Model),
            ))
            .child(gives(
                42.,
                wear(
                    "effort",
                    &effort_look,
                    false,
                    dropdown(
                        "effort-button",
                        &effort_look,
                        effort_name,
                        has_efforts,
                    )
                    .tooltip(say("chat_header.effort_tip", &[]))
                    .cursor_pointer().opens_on_press(self.menu == Some(Menu::Effort), cx.listener(move |this, _, _, cx| {
                        if has_efforts {
                            this.toggle_menu(Menu::Effort, cx)
                        }
                    })),
                ),
                menu_for(Menu::Effort),
            ))
            .child(gives(
                42.,
                wear(
                    "mode",
                    &mode_look,
                    false,
                    dropdown("mode-button", &mode_look, mode_label, true)
                        .tooltip(say("chat_header.mode_tip", &[]))
                        .opens_on_press(self.menu == Some(Menu::Mode), cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Mode, cx))),
                ),
                menu_for(Menu::Mode),
            ))
            .child(super::side_panel::signal::header_button(header_ink, size, cx))
            .child(wear(
                "panel-toggle",
                &panel_look,
                self.view.side_panel_open,
                icon_button("panel-toggle-button")
                    .tooltip(format!(
                        "{} (Ctrl+Alt+B)",
                        say("side_panel.toggle_tip", &[])
                    ))
                    .child(
                        tinted("adwaita/sidebar-show-right-symbolic.svg", ink_of(&panel_look)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let open = this.view.side_panel_open;
                        this.set_panel(!open, cx);
                    })),
            ))
            .child(hang(
                wear(
                    "main-menu",
                    &menu_look,
                    false,
                    icon_button("main-menu-button")
                        .tooltip(say("window.menu_tip", &[]))
                        .child(
                            // (GTK's open-menu icon at its 16 px: Lucide's was drawn smaller)
                            tinted("adwaita/open-menu-symbolic.svg", ink_of(&menu_look)),
                        )
                        .opens_on_press(self.menu == Some(Menu::Main), cx.listener(|this, _, _, cx| this.toggle_menu(Menu::Main, cx))),
                ),
                menu_for(Menu::Main),
            ));
        // (the package's own CSS on the bar, IceWM's title gradient: under it, the bar's clear)
        let bar = skin.dress(div().w_full().h(px(metrics.bar)), &header_css);
        bar.child(
            TitleBar::new()
                .h(px(metrics.bar))
                .bg(gpui::transparent_black())
                .border_0()
                .pl_0()
                .child(
                    row()
                        .relative()
                        .size_full()
                        .justify_between()
                        .child(track(self.header_width.clone()))
                        // (centred as libadwaita centres a title: clear of the wider end on both sides while that leaves it
                        // room, else in what's between the two ends; cut with "…" where it would reach either; the bar and
                        // its ends measured as they were last drawn)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left(px(title_left))
                                .right(px(title_right))
                                .flex()
                                .items_center()
                                .justify_center()
                                // (no room for a word of it: none, not a lone "…")
                                .children((self.header_width.get() - title_left - title_right >= 40.).then(||
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(ink)
                                        .when_some(title_font, |el, font| {
                                            el.font_family(font).text_size(px(metrics.body * 1.5))
                                        })
                                        .child(title)
                                )),
                        )
                        // (a sidebar the window's whole height (the skin's): the start drawn at its top, the bar's own
                        // start empty)
                        .child(if self.sidebar_full(skin) {
                            *self.sidebar_start.borrow_mut() = Some(left.into_any_element());
                            measured(row(), self.header_left.clone())
                        } else {
                            measured(left, self.header_left.clone())
                        })
                        // (room kept for the title: the pickers after it give way first)
                        .child(div().flex_shrink(if tight { 50. } else { 1. }).w(px(title_room)).min_w_0())
                        .child(measured(right, self.header_right.clone()).min_w_0().flex_shrink(1.)),
                ),
        )
    }

    /// Meta's or the Shared docs' page, as GTK's: its icon and its title, in the chat's place.
    fn aside_page(&mut self, aside: super::Aside, skin: &Rc<Skin>, metrics: Metrics, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        // (the Shared notebook, as a Bot's Memory page shows a Bot's (its own frame, the theme's glass, the full-width
        // setting))
        if aside == super::Aside::Shared
            && let Some(pane) = self.shared.clone()
        {
            let full = self.side.frame.settings.as_ref().is_none_or(|s| client_core::side_panel::memory::full_width(&s.current()));
            let glass = skin.look.glass.filter(|_| skin.scened()).map(|g| (super::skin::hsla(g.edge), g.pane));
            pane.update(cx, |p, _| {
                p.set_full_width(full);
                p.glass = glass;
            });
            return div().flex().flex_1().min_h_0().min_w_0().child(div().size_full().child(pane));
        }
        if aside == super::Aside::Meta {
            return div().flex().flex_1().min_h_0().min_w_0().child(self.meta_view(metrics, window, cx));
        }
        let (icon_path, title) = match aside {
            super::Aside::Meta => ("baude/baude-meta-symbolic.svg", say("meta_settings.title", &[])),
            super::Aside::Shared => ("adwaita/text-x-generic-symbolic.svg", say("shared_docs.title", &[])),
        };
        div().flex().flex_1().min_h_0().child(
            column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(24.))
                .rounded(px(4.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.list)
                .child(svg().path(icon_path).size(px(128.)).text_color(theme.muted_foreground.opacity(0.5)))
                .child(div().text_size(px(26.)).font_weight(FontWeight::BOLD).child(title)),
        )
    }

    /// A group's heading: its name small, bold and faint (the window's folder's in the
    /// accent), an arrow beside it that folds it, shown while the pointer's near or while it's folded; its + at the end
    /// starts a chat in its folder, on its host.
    #[allow(clippy::too_many_arguments)]
    fn group_heading(
        &self,
        group: &desktop::SidebarGroup,
        folded: bool,
        first: bool,
        dressed: bool,
        folder_ink: Option<Hsla>,
        metrics: Metrics,
        skin: &Rc<Skin>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let key = group.key.clone();
        let hover_group = SharedString::from(format!("heading:{}", group.key));
        // (the package's own CSS for a heading: its words' colour, and what the row's painted with, XP's white slab)
        let list = Node::new("list", &["navigation-sidebar"]);
        let heading = Node::new("row", &[]).at(first, false);
        let folder = Node::new("label", if group.current { &["sidebar-folder", "current"] } else { &["sidebar-folder"] });
        let words = skin.css(&[FRAME, SIDEBAR, list, heading, folder]);
        let slab = Some(skin.css(&[FRAME, SIDEBAR, list, heading])).filter(|css| !dressed && css.has_background());
        // (none of its own for the current folder's: that stays the accent)
        let plain = || skin.css(&[FRAME, SIDEBAR, list, heading, Node::new("label", &["sidebar-folder"])]).color;
        let own = words.color.filter(|c| !dressed && !(group.current && plain() == Some(*c))).map(hsla).map(|c| {
            if slab.is_some() { c } else { Hsla { a: c.a, ..frontend_gpui::theme::seen_on(c, theme.sidebar, theme.foreground) } }
        });
        let folder_ink = folder_ink.or(own.filter(|_| slab.is_some()));
        let (colour, opacity) = if let Some(own) = own {
            (own, 1.)
        } else if group.current {
            (if dressed { skin.gold() } else { theme.link }, 1.)
        } else {
            (folder_ink.unwrap_or(theme.foreground), if dressed { 1. } else { 0.6 })
        };
        let arrow = tree::fold_button(
            SharedString::from(format!("fold:{}", group.key)), folded, folder_ink.unwrap_or(theme.foreground),
        )
            .opacity(if folded { 0.75 } else { 0. })
            .group_hover(hover_group.clone(), |s| s.opacity(0.75))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.view.folded_groups.remove(&key) {
                    this.view.folded_groups.insert(key.clone());
                }
                cx.notify();
            }));
        // (its +: a new chat in the folder, on its host; one here only while the folder's still there)
        let plus = group
            .start_in
            .clone()
            .filter(|(host, folder)| self.frame.local.as_ref() != Some(host) || self.sidebar_dirs.exists(folder))
            .map(|(host, folder)| {
                let mine = self.frame.local.as_ref() == Some(&host);
                let tip = if mine {
                    say("sidebar.new_session_in", &[("folder", group.tooltip.as_str().into())])
                } else {
                    let name = self.frame.new_hosts.iter().find(|h| h.remote == host).map_or(host.clone(), |h| h.name.clone());
                    say(
                        "sidebar.new_session_in_on",
                        &[("folder", group.tooltip.as_str().into()), ("host", name.into())],
                    )
                };
                div()
                    .id(SharedString::from(format!("plus:{}", group.key)))
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .opacity(0.75)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                    .child(tinted("adwaita/list-add-symbolic.svg", folder_ink.unwrap_or(theme.foreground)))
                    .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.new_host = Some(host.clone());
                        this.start(Some(folder.clone()), cx)
                    }))
            });
        let tooltip = if group.tooltip.is_empty() { group.title.clone() } else { group.tooltip.clone() };
        let face = row();
        let face = match &slab {
            Some(css) => skin.dress(face, css),
            None => face,
        };
        face
            .id(SharedString::from(format!("group:{}", group.key)))
            .group(hover_group)
            .gap(px(2.))
            .mt(px(if first { 0. } else { tree::HEADER_TOP } + tree::SPACE))
            .mx(px(tree::MARGIN + if dressed { 6. } else { 0. }))
            .pl(px(tree::PAD_H + tree::HEADER_START))
            .pr(px(tree::PAD_H))
            .min_h(px(tree::ROW))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(colour)
                    .opacity(opacity)
                    .when(!dressed || skin.font("title").is_none(), |el| {
                        el.text_size(px(metrics.body * 0.85)).font_weight(FontWeight::BOLD)
                    })
                    .when_some(skin.font("title").filter(|_| dressed), |el, font| {
                        el.font_family(font).text_size(px(metrics.body * 1.45))
                    })
                    .child(group.title.clone()),
            )
            .child(arrow)
            .child(div().flex_1())
            .children(plus)
            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tooltip.clone()).build(window, cx))
            .into_any_element()
    }

    fn sidebar_view(
        &self,
        skin: &Rc<Skin>,
        metrics: Metrics,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // (the chats open in the wells besides the active one: each pane's own open chat, marked in the list)
        let lit_chat = self.lit_chat().cloned();
        let in_panes: Vec<client_core::state::HostItem> = {
            let active = self.active_well();
            let mut ids: Vec<_> = self.wells.iter().map(|w| w.id).collect();
            ids.push(super::wells::MAIN);
            ids.into_iter().filter(|id| *id != active).filter_map(|id| self.well_chat(id)).collect()
        };
        let theme = cx.theme().clone();
        let look = &skin.look;
        let dressed = look.dressed();
        let dim = theme.muted_foreground;
        // (by its name; one kept that isn't reached, by the name it had)
        let new_key = self.host_for_new();
        let host = if self.scene_host_hold { "Studio".to_owned() } else { new_key
            .as_ref()
            .and_then(|key| self.frame.new_hosts.iter().find(|h| &h.remote == key))
            .map(|h| h.name.clone())
            // (one not reached now, by its name still)
            .or_else(|| new_key.as_ref().filter(|k| self.frame.local.as_ref() != Some(k)).map(|k| self.new_host_name(k)))
            .unwrap_or_else(|| say("senders.local", &[])) };
        // (the host picked isn't there, or is deactivated: said over its chats, as they were last seen,
        // quietly)
        let host_note = new_key.filter(|k| self.frame.local.as_ref() != Some(k)).and_then(|key| {
            let name = self.new_host_name(&key);
            self.network.read(|app| desktop::host_state(app, &key, &name))
        });
        let mut menu = self
            .menu
            .map(|open| (open, self.menu_view(open, cx).into_any_element()));
        let mut menu_for = |which: Menu| {
            menu.take_if(|(open, _)| *open == which)
                .map(|(_, element)| element)
        };
        // (a flat button's row, sidebar_action's: 28 tall, its icon and its word 10 apart, lit as a flat button is)
        // (a package's own CSS for the sidebar's actions, as its GTK look has them (.session-sidebar .sidebar-action:
        // IceWM's raised buttons, New session, the first box's, its Start button with its picture), else libadwaita's
        // flat rows)
        let nav_path = |first: bool, current: bool| {
            // (GTK's: flat buttons, so a package's selectors match)
            let classes: &'static [&'static str] = if current { &["flat", "sidebar-action", "current"] } else { &["flat", "sidebar-action"] };
            [
                FRAME,
                Node::new("box", &["baude-sidebar", "session-sidebar"]),
                Node::new("box", &["sidebar-top"]),
                Node::new("box", &[]).at(first, !first),
                Node::new("button", classes),
            ]
        };
        // (a row the package dresses shows it's the one open its own way (its .current), not with the lit fill)
        let nav_dressed = |first: bool, current: bool| !skin.css(&nav_path(first, current)).is_empty();
        let nav_row = |id: &'static str, path: &'static str, label: String, first: bool, current: bool| {
            let css = skin.css(&nav_path(first, current));
            let face = row().id(id).min_h(px(28.).max(gpui_kit::icon_pixels(16.))).px(px(10.)).gap(px(10.)).cursor_pointer().rounded(px(6.));
            if css.is_empty() {
                return face
                    .hover(|s| s.bg(theme.foreground.opacity(0.06)))
                    .child(icon(path).text_color(theme.foreground))
                    .child(div().min_w_0().truncate().child(label));
            }
            // (what it doesn't say left as libadwaita's: its corners; its look the same under the pointer, as a classic
            // raised button's is)
            // (its icon hidden where the package hides it: its picture drawn in its place)
            let mut at = nav_path(first, current).to_vec();
            at.push(Node::new("image", &[]));
            let hidden = skin.css(&at).opacity == Some(0.);
            let ink = css.color.map(frontend_gpui::skin::hsla).unwrap_or(theme.foreground);
            skin.dress(face, &css)
                .text_color(ink)
                .child(icon(path).text_color(ink).when(hidden, |i| i.opacity(0.)))
                .child(div().min_w_0().truncate().child(label))
        };
        // (GTK's menu buttons: a button's height, 34; the two centred under the search, as GTK's (owner, 2026-12-14))
        let filter_ink = skin.css(&[FRAME, SIDEBAR, Node::new("label", &["dim-label"])]).color.map(hsla).unwrap_or(dim);
        let filters = row()
            .w_full()
            .justify_center()
            .h(px(34.))
            .gap(px(2.))
            .mt(px(2.))
            .text_size(px(metrics.caption))
            .text_color(filter_ink)
            .child(hang(
                flat("hosts").h(px(34.)).selected(self.menu == Some(Menu::Hosts))
                    .child(
                        // (quiet, as GTK's: dim, the caption's size, not bold)
                        row()
                            .gap(px(4.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(filter_ink)
                            .text_size(px(metrics.caption))
                            .child(filter_label(
                                &say("subscriptions.all_hosts", &[]),
                                self.view.sidebar_hosts.len(),
                            ))
                            .child(tinted("adwaita/pan-down-symbolic.svg", filter_ink)),
                    )
                    .opens_on_press(self.menu == Some(Menu::Hosts), cx.listener(|this, _, window, cx| { this.toggle_menu(Menu::Hosts, cx); if this.menu == Some(Menu::Hosts) { this.host_list_opened(window, cx) } else { this.host_list_closed(window, cx) } })),
                menu_for(Menu::Hosts),
            ))
            .child(hang(
                flat("groups").h(px(34.)).selected(self.menu == Some(Menu::Groups))
                    .child(
                        // (quiet, as GTK's: dim, the caption's size, not bold)
                        row()
                            .gap(px(4.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(filter_ink)
                            .text_size(px(metrics.caption))
                            .child(if self.view.sidebar_groups.is_empty() {
                                say("sidebar.all_groups", &[])
                            } else {
                                filter_label(&say("sidebar.groups", &[]), self.view.sidebar_groups.len())
                            })
                            .child(tinted("adwaita/pan-down-symbolic.svg", filter_ink)),
                    )
                    .opens_on_press(self.menu == Some(Menu::Groups), cx.listener(|this, _, window, cx| { this.toggle_menu(Menu::Groups, cx); if this.menu == Some(Menu::Groups) { this.list_opened(&say("sidebar.search_groups", &[]), window, cx) } else { this.host_list_closed(window, cx) } })),
                menu_for(Menu::Groups),
            ));
        let inbox_count = self.network.read(client_core::inbox::waiting_count);
        let aside = self.aside;
        let lit = theme.foreground.opacity(0.1);
        // (GTK's sidebar-top: New session and its host, Open folder, Inbox, Meta, Shared, the search, its filters)
        let head = column()
            .gap(px(4.))
            .px(px(8.))
            .pt(px(8.))
            .pb(px(4.))
            .child(
                // (the host's button as tall as New session, whatever the text's and icons' size: stretched to the row)
                row()
                    .items_stretch()
                    .gap(px(2.))
                    .child(
                        nav_row(
                            "new",
                            "adwaita/document-new-symbolic.svg",
                            say("sidebar.new_session", &[]),
                            true,
                            false,
                        )
                        .flex_1()
                        .min_w_0()
                        .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new("Ctrl+N").build(window, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let cwd = this.cwd.clone();
                            this.start(cwd, cx)
                        })),
                    )
                    .child(hang(
                        {
                            let bounds = self.host_button_bounds.clone();
                            div()
                            .flex()
                            .min_w_0()
                            .on_children_prepainted(move |children, _, _| bounds.set(children.first().copied()))
                            .id("new-host-menu")
                            .child(flat("new-host").h_auto().flex_shrink(1.).min_w_0().selected(self.menu == Some(Menu::Host))
                                .tooltip(say("sidebar.host_picker_tip", &[]))
                                .child(row().min_w_0().gap(px(6.)).text_size(px(metrics.body)).child(div().min_w_0().truncate().child(host))
                                    .child(tinted("adwaita/pan-down-symbolic.svg", theme.foreground)))
                                .on_mouse_down(gpui::MouseButton::Right, cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.host_press = None;
                                    this.show_host_actions(ev.position, window, cx);
                                }))
                                .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.host_press = None))
                                .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.host_press = None))
                                .opens_on_press(self.menu == Some(Menu::Host), cx.listener(|this, ev: &gpui::ClickEvent, window, cx| {
                                    this.toggle_menu(Menu::Host, cx);
                                    if this.menu == Some(Menu::Host) {
                                        this.host_list_opened(window, cx);
                                        // (held where it is, its actions in its list's place; dragged off, an item of the list)
                                        if matches!(ev, gpui::ClickEvent::Mouse(_)) { this.begin_host_press(window.mouse_position(), window, cx); }
                                    }
                                    else { this.host_list_closed(window, cx) }
                                })))
                        },
                        menu_for(Menu::Host),
                    // (a long name cut short: New session keeps some of the row)
                    ).flex().min_w_0().max_w(gpui::relative(0.6))),
            )
            // (Open folder: the open chat carried on in a folder picked, else a new chat there; on another machine's
            // host picked beside New session, a folder there: Shell::open_folder)
            .child(
                nav_row("open-folder", "adwaita/folder-open-symbolic.svg", say("feedback.open_folder", &[]), false, false)
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("sidebar.open_folder_tip", &[])).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.open_folder(window, cx))),
            )
            .child(
                // (in foil when the skin dresses it so: GTK's .skin-foil, its icon in the foil's ink too)
                match skin.inbox_foil() {
                    Some(foil) => skin.foil(
                        &foil,
                        "inbox",
                        metrics.body,
                        self.view.inbox_open && aside.is_none(),
                        row()
                            .px(px(10.))
                            .gap(px(10.))
                            .child(icon("adwaita/mail-unread-symbolic.svg").text_color(hsla(foil.ink)))
                            .child(say("inbox.title", &[])),
                    ),
                    None => nav_row("inbox", "adwaita/mail-unread-symbolic.svg", say("inbox.title", &[]), false, self.view.inbox_open && aside.is_none()),
                }
                .mt(px(2.))
                .when(inbox_count > 0, |el| {
                    let ink = skin.inbox_foil().map_or(dim, |foil| hsla(foil.ink));
                    el.child(div().flex_1()).child(div().text_color(ink).child(inbox_count.to_string()))
                })
                .when(self.view.inbox_open && aside.is_none() && (skin.inbox_foil().is_some() || !nav_dressed(false, true)), |el| el.bg(lit))
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("inbox.tip", &[])).build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| this.show_inbox(cx))),
            )
            .child(
                nav_row("meta", "baude/baude-meta-symbolic.svg", say("meta_settings.title", &[]), false, aside == Some(super::Aside::Meta))
                    .mt(px(2.))
                    .when(aside == Some(super::Aside::Meta) && !nav_dressed(false, true), |el| el.bg(lit))
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("meta.row_tip", &[])).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| { this.show_aside(super::Aside::Meta, cx); this.meta.input.update(cx, |i,cx| i.focus(window,cx)); })),
            )
            .child(
                nav_row("shared", "adwaita/text-x-generic-symbolic.svg", say("shared_docs.title", &[]), false, aside == Some(super::Aside::Shared))
                    .mt(px(2.))
                    .when(aside == Some(super::Aside::Shared) && !nav_dressed(false, true), |el| el.bg(lit))
                    .tooltip(|window, cx| {
                        gpui_kit::tooltip::Tooltip::new(say("shared_docs.row_tip", &[])).build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.show_aside(super::Aside::Shared, cx))),
            )
            // (a skin with a Search row (Claude's): the search box and its filters only once it's clicked, a plain row
            // till then)
            .map(|head| {
                // (the field kept while something's searched for, however it came: a scene's search:TEXT too)
                if skin.look.search_row && !self.search_shown && self.view.sidebar_query.is_empty() {
                    return head.child(
                        nav_row("search-row", "adwaita/system-search-symbolic.svg", say("common.search", &[]), false, false)
                            .mt(px(2.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.search_shown = true;
                                // (focused once the field's drawn: it isn't in the window till the next frame)
                                let search = this.search.clone();
                                window.on_next_frame(move |window, cx| search.update(cx, |s, cx| s.focus(window, cx)));
                                cx.notify();
                            })),
                    );
                }
                head
            // (a search entry as libadwaita draws one in a sidebar: filled, no border, its glass at the start; a package's
                // own CSS for entries, as its GTK look has it, instead (IceWM's sunken white field))
                .child({
                    let entry_css = skin.css(&[FRAME, SIDEBAR, Node::new("entry", &[])]);
                    let field = div().mt(px(6.)).h(px(34.)).px(px(8.)).flex().items_center().rounded(px(8.)).bg(theme.foreground.opacity(0.1));
                    // (what it doesn't say left as libadwaita's)
                    if entry_css.is_empty() { field } else { skin.dress(field, &entry_css) }
                }
                        .child(
                            Input::new(&self.search)
                                .appearance(false)
                                .prefix(icon("adwaita/system-search-symbolic.svg").text_color(dim))
                                .cleanable(true),
                        ),
                )
                    .child(filters)
            });
        // (the package's own CSS for it first, Aero's white glass; else the skin's glass)
        let top_css = skin.css(&[FRAME, SIDEBAR, Node::new("box", &["sidebar-top"])]);
        let head = if !top_css.is_empty() {
            skin.dress(div().mx(px(6.)).mt(px(6.)), &top_css)
                .child(head)
        } else if dressed {
            skin.glass(head).mx(px(6.)).mt(px(6.))
        } else {
            head
        };

        let mut rows = column()
            .id("session-list")
            .flex_1()
            .overflow_y_scroll()
            // (a navigation list's own padding above its first row, as GTK's)
            .pt(px(if dressed { 0. } else { 8. }))
            .pb(px(12.))
            .gap(px(if dressed { 8. } else { 0. }));
        let folder_ink = skin.header_ink().filter(|_| dressed);
        let searching = !self.view.sidebar_query.trim().is_empty();
        let found = session_highlight(&self.view.sidebar_query, cx);
        use super::row_menu::{ChatDrag, MoveBadge};
        let picked_rows = Rc::new(self.picks.picked.clone());
        let target_ink = theme.primary.opacity(0.32);
        let mut first_header = true;
        // (hosts deactivated: their chats greyed, no crossed-out cloud: it's not a lost connection)
        let off_hosts: std::collections::BTreeSet<String> =
            self.network.read(|app| app.hosts.remotes.iter().filter(|(_, r)| r.deactivated).map(|(k, _)| k.clone()).collect());
        for group in &self.frame.groups {
            let folded = self.view.folded_groups.contains(&group.key) && !searching;
            // (the Bots have no heading of their own: their pictures say it)
            if !group.bots {
                rows = rows.child(self.group_heading(group, folded, first_header, dressed, folder_ink, metrics, skin, cx));
                first_header = false;
            }
            if folded && !group.bots {
                continue;
            }
            // (a skin's cards: each top-level chat and the sub-chats under it one card (card-top … card-bottom),
            // its paper picked for it, its rows' tree lines in its ink: its kind, key, ink and rows so far)
            let mut card: Option<(String, String, Hsla, Vec<AnyElement>, Option<baude_theme::skin::BotLook>)> = None;
            // (a group whose kind isn't a card this skin draws: its rows plain, as GTK leaves them)
            let mut plain_card = false;
            let mut parents = Vec::new();
            for (row_idx, chat_row) in group.rows.iter().enumerate() {
                parents.truncate(chat_row.depth);
                let ancestors = Rc::new(parents.clone());
                parents.push(chat_row.item());
                let chat = &chat_row.item();
                let active = self.view.selected_chat.as_ref() == Some(chat) && !self.view.inbox_open && self.aside.is_none();
                // (open in another of the window's wells, or a frame's: a fainter shade of the selected row's, no edge)
                let in_pane = !active && in_panes.contains(chat);
                // (picked in ⌘K or the @ list: which of these it is)
                let lit = lit_chat.as_ref() == Some(chat);
                const SELECTED: &[&str] = &["selected"];
                let list = Node::new("list", &["navigation-sidebar"]);
                let chat_node = Node::new("row", &["chat-row"]).with_states(if active { SELECTED } else { &[] });
                let title = desktop::chat_title(&chat_row.chat);
                let depth = chat_row.depth;
                let is_bot = (group.bots && depth == 0) || chat_row.bot_row();
                let a_bot = chat_row.chat.bot.as_ref().and_then(Option::as_ref);
                let sub_bot = a_bot.is_some() && depth > 0;
                let picture = a_bot
                    .filter(|_| is_bot || sub_bot)
                    .and_then(|b| b.picture.as_ref()?.as_ref())
                    .map(|p| p.to_string())
                    .and_then(|stamp| self.bot_pictures.get(&(chat.host.clone(), chat.id.clone(), stamp)).cloned());
                let geometry = tree::Geometry::of(&group.rows, row_idx, group.bots);
                let item = chat.clone();
                // (a theme that sets a row's words in a colour of their own (XP's, and the selected one's in XP and
                // IceWM): everything on the row is drawn in it, dimmed where it'd be dim)
                let label = skin.css(&[FRAME, SIDEBAR, list, chat_node, Node::new("label", &[])]);
                let row_ink = label.color.map(hsla).filter(|_| !dressed);
                let dim = row_ink.map_or(dim, |ink| ink.opacity(0.7));
                let ink = if chat_row.asleep { dim } else { row_ink.unwrap_or(theme.foreground) };
                let line_colour = ink.opacity(0.35);
                let avatar = |size: f32| -> AnyElement {
                    match picture.clone() {
                        // (set into the page, as GTK's picture-frame and its shade)
                        Some(picture) => frontend_gpui::faces::shaded(
                            img(picture).size_full().rounded_full().object_fit(gpui::ObjectFit::Cover),
                            size,
                        ),
                        None => super::prefs_kit::avatar(&title, size),
                    }
                };
                // (its line: Title ··· [cloud] [zzz] [dot]; a Bot's picture and name in its place)
                let mut line = row()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pr(px(tree::END))
                    .gap(px(if is_bot { tree::AVATAR_GAP } else { tree::GAP }));
                line = if is_bot {
                    line.pl(px(tree::BOT_START)).child(avatar(tree::AVATAR))
                } else {
                    line.pl(px(tree::start(depth)))
                        .when(sub_bot, |el| el.child(avatar(tree::SUB_AVATAR)))
                };
                let said = match chat_row.dot {
                    Dot::Working => "common.working",
                    Dot::Waiting => "asks.waiting",
                    Dot::Done => "sidebar.finished",
                    Dot::Inactive => "",
                };
                let dot = frontend_gpui::theme::dot_colour(chat_row.dot, cx).map(|colour| {
                    let colour = match (chat_row.dot, row_ink) {
                        (Dot::Working, Some(ink)) => ink.opacity(0.55),
                        // (blue on a selected row's blue isn't seen: its words' colour there)
                        (Dot::Done, Some(ink)) if active => ink,
                        _ => colour,
                    };
                    (colour, say(said, &[]))
                });
                let line = line
                    .child(
                        // (cut where it's too long, faded out there, never "…")
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .when(is_bot, |el| el.font_weight(FontWeight::SEMIBOLD))
                            .when(depth > 0, |el| el.opacity(if chat_row.asleep { 0.55 } else { 0.85 }))
                            .when_some(row_ink.filter(|_| active || !self.meta.marked.contains(chat)), |el, ink| el.text_color(ink))
                            // (greyed as a whole with its subscription disabled, in the theme's muted ink)
                            .when(chat_row.asleep, |el| el.text_color(dim))
                            // (greyed, as GTK's dim-label: its host out of reach or deactivated; a Bot's finished
                            // child on its archive clock; archived, and open (or up the open one's chain), where it was)
                            .when(
                                chat_row.dead
                                    || chat_row.chat.bot_child_archive_at.as_ref().is_some_and(Option::is_some)
                                    || (chat_row.chat.archived == Some(true) && group.key != "archived"),
                                |el| el.text_color(dim),
                            )
                            // (what's searched for shaded in its name, found.match's tint)
                            .child(super::fade_text::fade_text_found(title.clone(), found.clone())),
                    )
                    .when(chat_row.dead && !off_hosts.contains(&chat.host), |el| {
                        el.child(
                            div()
                                .id(SharedString::from(format!("dead:{}:{}", chat.host, chat.id)))
                                .child(tinted("baude/baude-no-connection-symbolic.svg", dim))
                                .tooltip(|window, cx| {
                                    gpui_kit::tooltip::Tooltip::new(say("sidebar.no_connection", &[])).build(window, cx)
                                }),
                        )
                    })
                    // (the chat a call's on (BaudeInternal#667): its waves, in the accent, wherever the window's looking)
                    .when(self.voice_owner() == Some(chat), |el| {
                        el.child(
                            div()
                                .id(SharedString::from(format!("voice:{}:{}", chat.host, chat.id)))
                                .flex_shrink_0()
                                .child(tinted("adwaita/audio-volume-high-symbolic.svg", row_ink.unwrap_or(theme.primary)))
                                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("voice.on_here_tip", &[])).build(window, cx)),
                        )
                    })
                    // (answers held for it (P314-1): a small "held" tag, dim)
                    .when(client_core::held::has_held(&chat_row.chat) || (!self.scene_held.is_empty() && self.view.selected_chat.as_ref() == Some(chat)), |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px(px(5.))
                                .rounded(px(4.))
                                .bg(row_ink.unwrap_or(theme.foreground).opacity(if row_ink.is_some() { 0.2 } else { 0.08 }))
                                .text_size(px(11.))
                                .text_color(dim)
                                .child(say("sidebar.held", &[])),
                        )
                    })
                    // (its subscription disabled: a zzz in the muted ink the row is greyed in, as GTK's: BaudeInternal#625)
                    .when(chat_row.asleep, |el| {
                        el.child(
                            div()
                                .id(SharedString::from(format!("asleep:{}:{}", chat.host, chat.id)))
                                .child(tinted("baude/baude-sleeping-symbolic.svg", dim))
                                .tooltip(|window, cx| {
                                    gpui_kit::tooltip::Tooltip::new(say("sidebar.subscription_disabled", &[]))
                                        .build(window, cx)
                                }),
                        )
                    })
                    .children(dot.map(|(colour, tip)| {
                        let colour = if chat_row.asleep { dim } else { colour };
                        // (a working chat's pulsing: a view of its own, so its frames draw it
                        // alone, not the window)
                        let pulsing = chat_row.dot == Dot::Working && !chat_row.asleep;
                        let drawn: AnyElement = if pulsing {
                            let still = self.scene_still;
                            let pulse = self
                                .pulse_dots
                                .borrow_mut()
                                .entry(chat.clone())
                                .or_insert_with(|| gpui::AppContext::new(cx, |_| super::fade_text::PulseDot::new(colour, still)))
                                .clone();
                            pulse.update(cx, |p, _| p.colour = colour);
                            pulse.into_any_element()
                        } else {
                            tinted("baude/baude-dot-symbolic.svg", colour).into_any_element()
                        };
                        div()
                            .id(SharedString::from(format!("dot:{}:{}", chat.host, chat.id)))
                            .flex_shrink_0()
                            .child(drawn)
                            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    }));
                let tip = self.frame.row_tips.get(chat).cloned();
                let height = if is_bot { tree::BOT_ROW } else { tree::ROW };
                let (picked, cut) = (self.picks.picked.contains(chat), self.picks.cut.contains(chat));
                let scene_rows = self.scene_row_menu.is_some() || (cfg!(feature = "snapshot")
                    && self.area.scene.as_ref().is_some_and(|(s, _)| matches!(s.as_str(), "sidebar-pick" | "sidebar-drop")));
                let menu_item = chat.clone();
                let down = chat.clone();
                // (a right-click → New session not sent yet: grey where it'll be, nothing to open or right-click)
                let pending = chat.id.is_empty() || chat_row.unsaved;
                let marked = self.meta.marked.contains(chat);
                let drag = ChatDrag { item: chat.clone(), title: title.clone(), picked: picked_rows.clone() };
                let (over, target, name) = (chat.clone(), chat.clone(), title.clone());
                let hover_parents = ancestors.clone();
                let live_drag = self.chat_drag.clone();
                // (a tint over the row's own ground; where the theme gives its words a colour, on the page's: a tint alone
                // would leave them on the bar's)
                let tinted_ground = |tint: Hsla| if row_ink.is_some() && !active { theme.background.blend(tint) } else { tint };
                let target_ink = tinted_ground(target_ink);
                let rowed = |el: gpui::Stateful<Div>| {
                    if pending {
                        return el.opacity(0.5);
                    }
                    el.when_some(tip.clone(), |el, tip| {
                        el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .cursor_pointer()
                    // (lit while it's picked, dimmed while it's cut: waiting to be pasted under a Bot)
                    .when(picked, |el| el.bg(tinted_ground(theme.primary.opacity(0.22))))
                    .when(cut, |el| el.opacity(0.45))
                    // (pointed out by Meta (highlight_chats): its words in the accent till the next, as GTK's .accent)
                    .when(marked, |el| el.text_color(theme.primary))
                    // (its place kept only for the row-menu scene)
                    .when(scene_rows, |el| el.child(super::row_menu::place(menu_item.clone())))
                    .on_drag(drag, move |drag: &ChatDrag, offset, _, cx| {
                        live_drag.set(true);
                        gpui::AppContext::new(cx, |_| MoveBadge(drag.label(), live_drag.clone(), offset))
                    })
                    .when(!chat_row.dead, |el| el
                        .drag_over::<ChatDrag>(move |style, drag, _, _| {
                            if drag.can_nest(&over, &hover_parents) { style.bg(target_ink) } else { style }
                        })
                        .on_drop(cx.listener(move |this, drag: &ChatDrag, _, cx| {
                            this.drop_chats(drag, &target, &name, &ancestors, cx);
                        })))
                    // (its menu: client_core::row_menu)
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, window, cx| {
                            if super::row_menu::control_click(ev.modifiers.control) {
                                this.pick_click(&menu_item, true, ev.modifiers.shift, cx);
                            } else {
                                this.open_row_menu(menu_item.clone(), depth, ev.position, window, cx);
                            }
                            cx.stop_propagation();
                        }),
                    )
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        let m = ev.modifiers;
                        if m.secondary(cx) || m.control || m.shift {
                            this.pick_click(&down, m.secondary(cx) || m.control, m.shift, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        // GPUI's modifiers() reports mouse-up. Releasing Ctrl
                        // before the button must not open the row as well.
                        if let ClickEvent::Mouse(click) = ev {
                            let m = click.down.modifiers;
                            if m.control || m.secondary(cx) || m.shift { return; }
                        }
                        this.pick_click(&item, false, false, cx);
                        this.open_chat(item.clone(), window, cx);
                    }))
                };
                let id = SharedString::from(format!("{}:{}", chat.host, chat.id));
                if dressed && (depth == 0 || (card.is_none() && !plain_card)) {
                    // (a top-level chat starts a card: as GTK's dress_sidebar, its paper by how many hang under it, a
                    // Bot's its own look's; while searching, what it was before (the rows under it may be hidden))
                    if let Some((kind, key, _, els, bot_look)) = card.take() {
                        rows = rows.child(dress(skin, &kind, &key, els, bot_look).mx(px(12.)));
                    }
                    let kids = group.rows[row_idx + 1..].iter().take_while(|r| r.depth > 0).count();
                    let bot = is_bot && !chat_row.dead;
                    let bot_look = look.bot_look(&chat.id).filter(|_| bot);
                    let picked = bot_look.map_or_else(|| look.card_for(&chat.id, kids, bot), |l| l.0.to_owned());
                    let kind = if searching {
                        self.cards_kept.borrow().get(&chat.id).cloned().unwrap_or(picked)
                    } else {
                        let mut kept = self.cards_kept.borrow_mut();
                        for r in std::iter::once(chat_row).chain(group.rows[row_idx + 1..].iter().take_while(|r| r.depth > 0)) {
                            kept.insert(r.chat.id.clone(), picked.clone());
                        }
                        picked
                    };
                    plain_card = !baude_theme::skin::KINDS.contains(&kind.as_str()) || kind == "blob" && look.blob.is_none();
                    if !plain_card {
                        let ink = look.paper_of(&kind).map_or(theme.foreground, |p| hsla(p.ink));
                        // (a Bot's look kept for its trims while its paper's the one picked; searching, its paper alone)
                        let bot_look = bot_look.filter(|l| l.0 == kind);
                        card = Some((kind, chat.id.clone(), ink, Vec::new(), bot_look));
                    }
                }
                if dressed && let Some((_, _, ink, els, _)) = card.as_mut() {
                    let first = els.is_empty();
                    // (in the card's own room, whatever its kind leaves; its tree's lines, measured from a plain row's
                    // margins, moved back by them; the open one framed in gold, as GTK's .skin-card:selected)
                    let gold = skin.gold();
                    els.push(
                        div()
                            .relative()
                            .when(!first, |el| el.pt(px(tree::SPACE)))
                            .child(
                                rowed(
                                    div()
                                        .id(id)
                                        .h(px(height))
                                        .flex()
                                        .items_center()
                                        .rounded(px(4.))
                                        .when(active, |el| el.bg(ink.opacity(0.12)).border_2().border_color(gold))
                                        .hover(|s| s.bg(ink.opacity(0.06))),
                                )
                                .child(line),
                            )
                            .children(geometry.segments(height, ink.opacity(0.35)).into_iter().map(|seg| {
                                seg.ml(px(-(tree::MARGIN + tree::PAD_H))).when(first, |s| s.mt(px(-tree::SPACE)))
                            }))
                            .into_any_element(),
                    );
                    continue;
                }
                rows = rows.child({
                    // (the package's own CSS on the row, GTK's list.navigation-sidebar > row.chat-row, where it
                    // paints one: IceWM's navy selection; else the tokens' shade)
                    let css = skin.look(&[FRAME, SIDEBAR, list, chat_node]);
                    let inner = div()
                        .id(id)
                        .h(px(height))
                        .px(px(tree::PAD_H))
                        .flex()
                        .items_center()
                        .rounded(px(if is_bot { 10. } else { 6. }));
                    let inner = if css.rest.has_background() {
                        let hover = css.hover.clone();
                        skin.dress(inner, &css.rest).hover(move |s| super::skin::refine(s, &hover))
                    } else {
                        inner
                            .when(active, |el| el.bg(theme.foreground.opacity(0.1)))
                            .when(in_pane, |el| el.bg(theme.foreground.opacity(0.05)))
                            .when_some(css.rest.color, |el, color| el.text_color(hsla(color)))
                            .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                    };
                    // (over what the row has: the open chat may be the one picked)
                    let inner = inner.when(lit, |el| {
                        let tint = div().absolute().inset_0().rounded(px(if is_bot { 10. } else { 6. })).bg(theme.link.opacity(0.16));
                        el.relative().child(tint)
                    });
                    // (each row a row's space below the last, its tree's lines drawn over the gap between them)
                    tree::wrap(rowed(inner).child(line).into_any_element(), geometry.segments(height, line_colour))
                });
            }
            // (the group's last card)
            if let Some((kind, key, _, els, bot_look)) = card.take() {
                rows = rows.child(dress(skin, &kind, &key, els, bot_look).mx(px(12.)));
            }
        }
        // (its right edge dragged to make it wider or narrower, as GTK's paned: owner, 2026-12-13)
        let grip = div()
            .id("sidebar-rule")
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .w(px(4.))
            .cursor_col_resize()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, _| {
                    this.sidebar_drag = Some((f32::from(event.position.x), this.sidebar_wide()));
                }),
            )
            .on_drag(SidebarDrag, |_, _, _, cx: &mut App| gpui::AppContext::new(cx, |_| SidebarDragGhost));
        // (its ground: the theme's sidebar colour; a package's own CSS for it, GTK's .baude-sidebar/.session-sidebar (XP's
        // task pane: a blue gradient), over that, laid down before what's in it)
        let ground = column().relative().w(px(self.sidebar_wide())).flex_shrink_0().when(self.sidebar_full(skin), |el| el.h_full());
        let ground = if skin.scened() {
            ground
        } else {
            let css = skin.css(&[FRAME, Node::new("box", &["baude-sidebar", "session-sidebar"])]);
            let ground = ground.bg(theme.sidebar);
            if css.has_background() { skin.dress(ground, &css) } else { ground }
        };
        // (the window's whole height (the skin's): the bar's start at its top, clear of the window's own buttons)
        let start = self.sidebar_start.borrow_mut().take().map(|start| {
            row().w_full().h(px(metrics.bar)).flex_shrink_0().items_center().child(start)
        });
        let host_note = host_note.map(|said| {
            frontend_gpui::host_list::away_note(said, metrics.caption, &theme).mx(px(14.)).mt(px(4.))
        });
        ground
            .children(start)
            .child(head)
            .children(host_note)
            .child(rows)
            // The permanent headings are folders or dates. Offer actual
            // saved groups as drop targets without renaming any folder.
            .when(self.chat_drag.get() && cx.has_active_drag(), |bar| {
                let mut targets = column().id("chat-group-drops").max_h(px(150.)).overflow_y_scroll()
                    .flex_shrink_0().border_t_1().border_color(theme.border).py(px(4.));
                let mut groups = self.network.read(|app| client_core::row_menu::move_groups(app, &self.area.settings));
                groups.push(String::new());
                for group in &groups {
                    let key = group.clone();
                    targets = targets.child(row().id(SharedString::from(format!("drop-group-{key}")))
                        .h(px(tree::ROW)).flex_shrink_0().items_center().mx(px(tree::MARGIN))
                        .px(px(tree::PAD_H)).gap(px(tree::GAP)).rounded(px(6.))
                        .child(tinted("adwaita/folder-symbolic.svg", dim))
                        .child(div().truncate().child(desktop::group_label(group)))
                        .drag_over::<ChatDrag>(move |s, _, _, _| s.bg(target_ink))
                        .on_drop(cx.listener(move |this, drag: &ChatDrag, _, cx| this.drop_group(drag, &key, cx))));
                }
                bar.child(targets)
            })
            .child(grip)
            // (Update at its foot while a new version's there to restart onto: app_update.rs)
            .children(self.update_bar(cx))
    }

    fn menu_view(&self, menu: Menu, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let mut entries = column()
            .id("menu-entries")
            .gap_px()
            .max_h(px(if menu == Menu::Main { 1200. } else { 420. }))
            .overflow_y_scroll();
        match menu {
            Menu::Health => {
                // (this machine's host's health, what's wrong elsewhere (or, nothing, how each host's
                // link is), the memory line, then Recent: the notices shown lately, each with its button still working)
                let look = super::prefs_kit::Look::of(cx);
                let row_of = |icon: &str, title: String, sub: Option<String>| {
                    super::prefs_kit::action_row(
                        title,
                        sub.map(Into::into),
                        vec![super::prefs_kit::icon(super::prefs_kit::icon_path(icon), 16.).text_color(look.fg).into_any_element()],
                        vec![],
                        look,
                    )
                    .into_any_element()
                };
                let mut body = column().gap(px(8.)).p(px(10.));
                if !self.area.paused.is_empty() {
                    let rows = self.area.paused.iter().map(|paused| {
                        let key = paused.key().to_owned();
                        let said = frontend_gpui::app_dialogs_ui::on_host(self, &key, client_core::restart_status::waits(true, 0));
                        let details = super::prefs_kit::text_button(SharedString::from(format!("paused-{key}")), say("hosts.restart_details", &[]))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.menu = None;
                                this.toast_action(super::area::ToastAction::WaitingFor(key.clone()), window, cx)
                            }));
                        let icon = super::prefs_kit::icon(super::prefs_kit::icon_path("media-playback-pause-symbolic"), 16.).text_color(look.fg);
                        super::prefs_kit::action_row(said, None, vec![icon.into_any_element()], vec![details.into_any_element()], look).into_any_element()
                    });
                    body = body.child(super::prefs_kit::boxed(rows.collect(), look));
                }
                if let Some((name, health)) = self.opened_health.as_ref().or(self.frame.local_health.as_ref()).filter(|(_, h)| !h.items.is_empty()) {
                    let rows = desktop::health_rows(health).into_iter().map(|r| row_of(r.icon, r.title, r.sub)).collect();
                    body = body
                        .child(super::prefs_kit::heading(say("health.title", &[("host", name.as_str().into())])))
                        .child(super::prefs_kit::boxed(rows, look));
                }
                let lines = if self.frame.problems.is_empty() { &self.frame.host_lines } else { &self.frame.problems };
                if !lines.is_empty() {
                    let icon = if self.frame.problems.is_empty() { "network-server-symbolic" } else { "dialog-warning-symbolic" };
                    let rows = lines.iter().map(|l| row_of(icon, l.clone(), None)).collect();
                    body = body.child(super::prefs_kit::boxed(rows, look));
                }
                if let Some(line) = self.frame.local_health.as_ref().and_then(|(_, h)| desktop::health_memory_line(h)) {
                    body = body.child(div().text_xs().text_color(look.dim).child(line));
                }
                body = body.child(super::prefs_kit::heading(say("health.recent", &[])));
                if self.area.recent.is_empty() {
                    body = body.child(div().text_color(look.dim).child(say("health.nothing_yet", &[])));
                } else {
                    let now = client_core::when::now();
                    let rows = self
                        .area
                        .recent
                        .iter()
                        .enumerate()
                        .map(|(i, n)| {
                            let button = n.button.clone().map(|(label, action)| {
                                super::prefs_kit::text_button(SharedString::from(format!("recent-{i}")), label)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.menu = None;
                                        this.toast_action(action.clone(), window, cx)
                                    }))
                                    .into_any_element()
                            });
                            super::prefs_kit::action_row(
                                n.text.clone(),
                                Some(client_core::when::clock_when(n.at, now).into()),
                                vec![],
                                button.into_iter().collect(),
                                look,
                            )
                            .into_any_element()
                        })
                        .collect();
                    body = body.child(super::prefs_kit::boxed(rows, look));
                }
                entries = entries.child(body);
            }
            Menu::Main => {
                for entry in self.main_entries.borrow_mut().take().unwrap_or_default() {
                    entries = entries.child(entry);
                }
            }
            Menu::Host | Menu::Hosts | Menu::Groups => {
                // (the one host list: New session's host, the Hosts filter, the Groups filter)
                let items: Vec<super::host_list::Item> = if menu == Menu::Groups {
                    self.frame
                        .all_groups
                        .iter()
                        .map(|g| super::host_list::Item { faint: None, key: g.clone(), name: desktop::group_label(g), icon: Some("adwaita/folder-symbolic.svg".into()) })
                        .collect()
                } else {
                    let hosts = if menu == Menu::Host { &self.frame.new_hosts } else { &self.frame.hosts };
                    hosts
                        .iter()
                        .map(|h| super::host_list::Item {
                            faint: (!h.alive).then(|| say("hosts.down", &[("host", h.name.as_str().into())])),
                            key: h.remote.clone(),
                            name: h.name.clone(),
                            icon: Some(super::prefs_kit::icon_path(h.icon())),
                        })
                        .collect()
                };
                let picked: Vec<String> = match menu {
                    Menu::Host => self.host_for_new().into_iter().collect(),
                    Menu::Hosts => self.view.sidebar_hosts.iter().cloned().collect(),
                    _ => self.view.sidebar_groups.iter().cloned().collect(),
                };
                let on_pick: super::host_list::OnPick = std::rc::Rc::new(move |this: &mut Shell, key: String, additive: bool, _: &mut Window, cx: &mut Context<Shell>| {
                    match menu {
                        Menu::Host => this.pick_new_host(key, cx),
                        Menu::Hosts => desktop::pick_filter(&mut this.view.sidebar_hosts, &key, additive),
                        _ => {
                            desktop::pick_filter(&mut this.view.sidebar_groups, &key, additive);
                            this.save_group_filter();
                        }
                    }
                    if !additive {
                        this.menu = None;
                    }
                    this.refresh(cx);
                });
                entries = if menu == Menu::Groups {
                    // (a group right-clicked: Rename Group…, Delete Group)
                    let on_menu: frontend_gpui::host_list::Menu<Shell> = std::rc::Rc::new(|this: &mut Shell, key: String, at, on, window: &mut Window, cx: &mut Context<Shell>| {
                        this.group_menu_at(key, at, on, window, cx);
                    });
                    entries.child(self.host_list_menu("groups", items, &picked, true, on_pick, on_menu, cx))
                } else {
                    entries.child(self.host_list(match menu { Menu::Host => "new-host", Menu::Hosts => "hosts", _ => "groups" }, items, &picked, menu != Menu::Host, on_pick, cx))
                };
                if menu == Menu::Groups {
                    entries = entries
                        .child(div().my(px(4.)).h(px(1.)).bg(theme.border))
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(2.))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.muted_foreground)
                                .child(say("sidebar.group_by", &[])),
                        );
                    for (mode, label_key) in [
                        (SidebarGrouping::Folder, "common.folder"),
                        (SidebarGrouping::Created, "sidebar.created"),
                        (SidebarGrouping::Updated, "sidebar.updated"),
                    ] {
                        let picked = self.view.sidebar_grouping == mode;
                        entries = entries.child(
                            menu_button(
                                SharedString::from(format!("group-by:{}", mode.as_str())),
                                say(label_key, &[]),
                                picked,
                            )
                            .cursor_pointer().on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.view.sidebar_grouping = mode;
                                    this.save_setting(|s| s.sidebar_group = Some(mode));
                                    this.menu = None;
                                    this.refresh(cx);
                                },
                            )),
                        );
                    }
                    // (and New Group…, no chat moved to it)
                    entries = entries.child(
                        menu_button("groups-new", format!("{}…", say("sidebar.new_group_ellipsis", &[])), false)
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.menu = None;
                                this.ask_new_group(None, window, cx);
                            })),
                    );
                }
            }
            Menu::Provider => {
                if let Some(picker) = self.provider_picker() {
                    let mut host = None;
                    for (i, c) in picker.choices.into_iter().enumerate() {
                        if host.as_ref() != Some(&c.host) {
                            if host.is_some() {
                                entries = entries.child(div().h(px(1.)).bg(theme.border));
                            }
                            entries = entries.child(super::prefs_kit::heading(c.host.clone()));
                            host = Some(c.host);
                        }
                        entries = entries.child(
                            menu_button(SharedString::from(format!("provider-{i}")), c.provider, i == picker.picked)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| this.pick_provider(c.value.clone(), cx))),
                        );
                    }
                }
            }
            Menu::Account => {
                if let Some(picker) = self.account_picker(cx) {
                    for (i, choice) in picker.choices.into_iter().enumerate() {
                        let (dimmed, gone) = (choice.dimmed, choice.gone);
                        entries = entries.child(
                            div()
                                .when(dimmed || gone, |d| d.opacity(0.5))
                                .child(
                                    menu_button(SharedString::from(format!("account-{i}")), choice.label.clone(), i == picker.picked)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            // (the one it's on: nothing to move)
                                            if i == picker.picked {
                                                this.menu = None;
                                                cx.notify();
                                            } else {
                                                this.use_account(choice.clone(), cx);
                                            }
                                        })),
                                ),
                        );
                    }
                }
            }
            Menu::Model | Menu::Mode | Menu::Effort => {
                let picked_model = self.provider_source();
                let mut options = Vec::new();
                match menu {
                    Menu::Model => {
                        // (Settings → Meta's palette too: model_palette; made as it opens, never an older one's)
                        // (by its key: one of several of its name, the one on the chat's host (P194-1))
                        let host = self.view.selected_chat.as_ref().map(|c| c.host.clone()).or_else(|| self.host_for_new());
                        let picked = self.frame.models.find(picked_model.as_deref()).map(|c| {
                            let value = c.value.clone();
                            // (run on another host: its copy there, not its namesake here)
                            let there = self.provider_picker().and_then(|p| {
                                let run = &p.choices[p.picked];
                                self.frame.models.of_kind(&run.source, &run.kind).map(|m| m.key.clone())
                            });
                            if let Some(key) = there { return key; }
                            match &host {
                                Some(host) => self.network.read(|app| self.frame.models.key_on(app, host, &value)),
                                None => c.key.clone(),
                            }
                        });
                        let ink = super::model_palette::Ink { fg: theme.popover_foreground, dim: theme.muted_foreground };
                        let pick: super::model_palette::Pick = {
                            let now = picked.clone();
                            Rc::new(move |this, value, _, cx| {
                                // (the one it's on: nothing to move)
                                if now.as_ref() == Some(&value) {
                                    this.menu = None;
                                    cx.notify();
                                } else {
                                    this.pick_header_model(value, cx);
                                }
                            })
                        };
                        entries = entries.child(self.model_palette("header", &self.header_model_entries(), picked.as_deref(), ink, pick, cx).max(376.));
                    }
                    Menu::Effort => {
                        if let Some(model) = self.frame.models.find(picked_model.as_deref()) {
                            let effort = model.shown_effort(self.header_options().effort.as_deref());
                            for level in &model.efforts {
                                options.push((
                                    level.clone(),
                                    chat::effort_label(level),
                                    effort.as_ref() == Some(level),
                                    ChatSetting::Effort(level.clone()),
                                ));
                            }
                        }
                    }
                    _ => {
                        let mode = self.chat_mode();
                        options.extend(
                            chat::permission_modes(picked_model.as_deref())
                                .into_iter()
                                .map(|(value, label)| {
                                    (
                                        value.to_string(),
                                        label,
                                        mode == value,
                                        ChatSetting::Mode(value.to_string()),
                                    )
                                }),
                        );
                    }
                }
                for (id, label, picked, setting) in options {
                    let button = menu_button(SharedString::from(id), label, picked)
                        .when(picked, |button| button.child(
                            icon("adwaita/object-select-symbolic.svg").text_color(theme.popover_foreground)
                        ))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.setting(setting.clone(), cx)));
                    entries = entries.child(button);
                }
            }
        }
        let width = match menu {
            Menu::Health => 380.,
            Menu::Main => Shell::main_menu_width(),
            Menu::Model => 290.,
            Menu::Account | Menu::Provider => 240.,
            Menu::Effort => 200.,
            Menu::Mode => 215.,
            Menu::Host | Menu::Hosts | Menu::Groups => 236.,
        };
        frontend_gpui::menu_ui::panel("menu", width, cx)
            .when(matches!(menu, Menu::Host | Menu::Hosts | Menu::Groups), |el| el.p(px(6.)))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                // (a group's own menu, over the Groups list it came from: a click there's its alone)
                if this.row_menu_open.as_ref().is_some_and(|m| m.over(window.window_handle())) {
                    return;
                }
                if frontend_gpui::menu_ui::over_list(this, window) {
                    return;
                }
                this.menu_closed = this.menu.take().map(|m| (m, std::time::Instant::now()));
                // (☰'s host list closed with it, not found open, its old search kept, as ☰ opens again)
                if this.area.drop.as_deref().is_some_and(|d| d.starts_with("family-")) {
                    this.area.drop = None;
                }
                this.host_list_closed(window, cx);
                cx.notify();
            }))
            .child(entries)
    }

    /// One layout for chat and Meta, whatever voice is doing: the text round the buttons in its corner. A call's live
    /// caption is laid out the same, in a field of its own: it never enters the editable draft.
    pub(super) fn voice_field(&self, meta: bool, corner: &Corner, window: &mut Window, cx: &mut gpui::App) -> Div {
        let field = if meta { &self.meta.input } else { &self.composer };
        let inset = ((28. - f32::from(window.rem_size()) * 1.25) / 2.).max(0.);
        let input = Input::new(field).appearance(false).px(px(0.)).py(px(inset));
        let caption = self.caption(meta);
        if !self.drawing_inactive && field.read(cx).value().is_empty() && !caption.trim().is_empty() {
            let shown = self.voice.caption_field(caption, window, cx);
            let shown = Input::new(&shown).appearance(false).px(px(0.)).py(px(inset));
            return div().relative().w_full()
                .child(div().text_color(cx.theme().muted_foreground).child(corner.wrap(shown, px(0.), cx)))
                // (over all of it, however many lines: a click or a key is the draft's, never the caption's)
                .child(div().absolute().inset_0().occlude().cursor_text()
                    .on_mouse_down(gpui::MouseButton::Left, {
                        let field = field.clone();
                        move |_, window, cx| field.update(cx, |i, cx| i.focus(window, cx))
                    })
                    .child(input));
        }
        div().w_full().child(corner.wrap(input, px(0.), cx))
    }

    pub(super) fn hold_hint(&self, meta: bool, cx: &Context<Self>) -> Option<AnyElement> {
        if let Some(d) = self.voice.dictation.as_ref() {
            if self.voice.draft_target.is_some() || self.voice.dictating_meta != meta { return None; }
            return Self::draft_hint(d, cx);
        }
        // (Space held in a Call: what letting it go does, the same chip)
        if self.voice.meta != meta { return None; }
        let (label, fill, expansion) = self.voice.call.as_ref()?.send_hint()?;
        Self::hold_chip(label, fill, expansion, cx)
    }

    pub(super) fn draft_hint(d: &baude_voice::Dictation, cx: &Context<Self>) -> Option<AnyElement> {
        Self::hold_chip(d.label, d.fill, d.expansion, cx)
    }

    /// A held key's chip: the mic, what letting go does, its sweep to the next.
    fn hold_chip(label: &'static str, fill: f32, expansion: f32, cx: &Context<Self>) -> Option<AnyElement> {
        Self::hold_chip_of("adwaita/audio-input-microphone-symbolic.svg", label, fill, expansion, cx)
    }

    /// A held key's chip with its icon (the mic for Space, ↵ for ⌘↵).
    fn hold_chip_of(icon: &'static str, label: &'static str, fill: f32, expansion: f32, cx: &Context<Self>) -> Option<AnyElement> {
        if label.is_empty() { return None; }
        let color = cx.theme().muted_foreground;
        let (side, _) = composer_corner::sizes(cx);
        let radius = px(8.);
        Some(row().relative().justify_center().gap(px(5. * expansion))
            .w(px(side + HOLD_WORDS * expansion)).h(px(side)).rounded(radius).overflow_hidden().flex_none()
            .bg(color.opacity(0.14)).text_color(color)
            .child(tinted(icon, color))
            .child(div().flex_none().max_w(px(HOLD_WORDS * expansion)).overflow_hidden()
                .whitespace_nowrap().opacity(expansion).child(label))
            .child(super::docs_pane::hold_fill(fill).rounded_tl(radius).rounded_bl(radius))
            .into_any_element())
    }

    pub(super) fn chat(
        &self,
        skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        // (the transcript's column as Adw.Clamp sizes one: its maximum, narrowing as the inside does)
        let mut metrics = metrics;
        let left = self.left_edge();
        let right = match self.panel_width_now() {
            w if w > 0. => w,
            _ => 8.,
        };
        let room = self.quad.as_ref().map(|q| q.chat_width(self.drawing_well, window)).unwrap_or_else(||f32::from(window.viewport_size().width) - left - right - 2.);
        // (Settings → Full-width text: the chat's column as wide as the window, not at most gap.chat-max)
        metrics.chat_max = if self.area.settings.full_width() {
            room.max(200.)
        } else {
            clamp_width(room, metrics.chat_max, metrics.chat_tighten)
        };
        // (once a frame: the active well's draw, not every well's)
        if !self.drawing_inactive {
            super::lightbox::new_frame();
        }
        let shown = Rc::clone(&self.shown);
        // (the chat's messages, cards and code at the chat's zoom: client_core::prefs, Ctrl/⌘ + − 0)
        let zoom = {
            use client_core::prefs::GeneralSettings;
            self.scene_zoom.unwrap_or_else(|| self.area.settings.zoom()) as f32
        };
        let mut item_metrics = metrics.zoomed(zoom);
        // (code blocks at most 2/3 of the chat's visible height, once it's known; the list measured again as it changes)
        let seen = f32::from(self.list.viewport_bounds().size.height);
        if seen > 0. {
            // (in 40 px steps: a line more in the box, or each frame of a resize, doesn't measure the whole list again)
            item_metrics.code_max = ((seen * 2. / 3. / 40.).floor() * 40.).max(160. * zoom);
        }
        // (and as its width does: the list would measure it all again anyway, but keep its place by the pixels scrolled
        // past the top of the message there, another part of it once its lines are longer or shorter: this keeps it by
        // how far through that message it is)
        let turned = self.applied_room.replace(Some(room)).is_some_and(|was| was != room);
        if self.applied_code_max.replace(Some(item_metrics.code_max)) != Some(item_metrics.code_max) || turned {
            self.list.remeasure();
        }
        let entity = cx.entity().downgrade();
        let disclosed = self.disclosed.clone();
        let dark = theme.mode.is_dark();
        // Do not hand GPUI indices measured for a different pane snapshot.
        if self.list.item_count() != shown.len() {
            self.list.reset(shown.len());
        }
        let item_skin = Rc::clone(skin);
        // (the open chat's permission asks, put in its running calls' cards)
        let asks = Rc::new(self.chat_asks());
        // (the chat's selection, as window points for its views to shade this frame)
        self.share_selection(window);
        let keys = Rc::clone(&self.shown_keys);
        // (the messages queued while the agent works: the list's last item, under the conversation and scrolled with
        // it, measured again as they change)
        let queued_chat = self.view.selected_chat.clone();
        let mut queued = queued_chat.as_ref().map(|chat| self.network.read(|app| client_core::queue::queued(app, chat))).unwrap_or_default();
        // A live send can beat the queue reply. The transcript owns that
        // ID as soon as it has a row, even before revert becomes available.
        queued.retain(|turn| !self.history.shows_turn(&turn.id));
        // (and what's on its way to it, from the moment it's sent: outgoing.rs)
        let (said, waiting) = self.outgoing_shown(&queued, cx);
        queued.extend(waiting);
        queued.extend(self.scene_queued.iter().cloned());
        // (and what its host holds for it, over them: held answers, P314-1)
        let held = Rc::new(self.held_shown());
        let unanswered_at = |id: &str| queued_chat.as_ref().and_then(|c| self.unanswered_by(&c.host, id));
        let seen_now: Vec<(String, String)> = held
            .iter()
            .map(|h| (h.id.clone(), h.said.clone()))
            .chain(said.iter().map(|m| (m.id.clone(), format!("{}\n{}\n{}", m.text, m.files.len(), m.unanswered.as_ref().map_or("", |u| &u.why)))))
            .chain(queued.iter().map(|t| (t.id.clone(), format!("{}\n{}", t.text, unanswered_at(&t.id).map(|u| u.why).unwrap_or_default()))))
            .collect();
        // (drawn under the last block: it measured again as they change, and the one that was last too as blocks come
        // or go, its height no longer theirs)
        let n = self.shown.len();
        let was = self.queued_seen.borrow().0;
        if self.queued_seen.borrow().1 != seen_now || (was != n && !seen_now.is_empty()) {
            *self.queued_seen.borrow_mut() = (n, seen_now);
            for last in [was, n] {
                if last > 0 && last <= n {
                    self.list.remeasure_items(last - 1..last);
                }
            }
        }
        // (what's said under those queued that their host hasn't confirmed it has)
        let unanswered: std::collections::BTreeMap<String, super::outgoing::Unconfirmed> =
            queued.iter().filter_map(|t| Some((t.id.clone(), unanswered_at(&t.id)?))).collect();
        let queued = Rc::new(queued);
        let scene_queued = !self.scene_queued.is_empty();
        // (its subscription disabled or used up: its host holds them till it's back, each with a muted zzz; the
        // queued-asleep scene's too)
        let asleep = self.scene_queued_asleep || queued_chat.as_ref().is_some_and(|c| self.chat_asleep(c, cx));
        let (chat_max, bubble, chat_v) = (metrics.chat_max, metrics.bubble, metrics.chat_v);
        let saying = !said.is_empty();
        // (what's under the last block: the messages just sent, then what's held and queued)
        let tail = {
            let (skin, said, held, queued) = (Rc::clone(skin), Rc::new(said), Rc::clone(&held), Rc::clone(&queued));
            let (disclosed, asks, entity, chat) = (self.disclosed.clone(), Rc::clone(&asks), entity.clone(), queued_chat);
            Rc::new(move |window: &mut Window, cx: &mut App| {
                let waiting = chat.as_ref().filter(|_| !queued.is_empty() || !held.is_empty());
                if said.is_empty() && waiting.is_none() { return None; }
                let mut tail = column().w_full();
                let mut i = 0;
                for m in said.iter() {
                    for block in &m.blocks {
                        tail = tail.child(transcript_item(&skin, block, n.saturating_sub(1), SAID_KEYS + i, &disclosed, &asks, &entity, item_metrics, dark, window, cx));
                        i += 1;
                    }
                    if let Some(under) = super::outgoing::going_under(&m.files, m.unanswered.as_ref(), &entity, cx) {
                        tail = tail.child(under_row(under, item_metrics.chat_h, chat_max));
                    }
                }
                if let Some(chat) = waiting {
                    tail = tail.child(queued_turns(chat, &held, &queued, &unanswered, &entity, item_metrics, chat_max, bubble, chat_v, scene_queued, asleep, window, cx));
                }
                Some(tail.into_any_element())
            })
        };
        // (no block yet to hang them under (its transcript still coming, a new chat): drawn under the list instead)
        let queued_alone = self.shown.is_empty().then(|| tail(window, cx)).flatten();
        // (its pictures kept as this well's (lightbox::scope): another pane on the same chat neither hidden by a flight out
        // of one here nor the place it flies from)
        let well = self.drawing_well;
        // (your own messages, each with its ⟳ (revert.rs); a revert waiting: it and what's after it hidden)
        let can_revert = self.can_revert();
        let own = Rc::clone(&self.revert_targets);
        // (only in its own chat, found by its uuid wherever it is now)
        let hidden_from = self
            .reverting
            .as_ref()
            .filter(|r| self.view.selected_chat.as_ref() == Some(&r.chat))
            .and_then(|r| own.iter().find(|(_, u)| u.as_str() == r.uuid.as_ref()).map(|(i, _)| *i));
        let reverter = cx.entity().downgrade();
        self.find_read(hidden_from, window, cx);
        let find = self.find.clone();
        // Trim after layout, when the list knows the closed card's height.
        // Scrolling up or incoming text consumes the remaining space.
        // GPUI skips painting if padding fills the viewport. Keep a pixel
        // free in addition to the list's eight pixels of top padding.
        let padding = self.collapse_room.map_or(0., |held| held.room.min((seen - 9.).max(0.)));
        if let Some(held) = self.collapse_room {
            // GPUI may have resumed following the padded end. Let new text
            // fill the gap before following the actual last row again.
            self.list.pause_following_tail();
            let weak = cx.entity().downgrade();
            window.defer(cx, move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    this.with_well(well, |this| {
                        if this.collapse_room != Some(held) {
                            return;
                        }
                        let top = -f32::from(this.list.scroll_px_offset_for_scrollbar().y);
                        // Scrollbar offsets omit list padding. Measure the actual
                        // gap instead, accounting for the eight-pixel top inset.
                        let gap = this.list.item_count().checked_sub(1)
                            .and_then(|last| this.list.bounds_for_item(last))
                            .map(|last| f32::from(this.list.viewport_bounds().bottom() - last.bottom()) - 8.);
                        let next = match held.next(top, gap) {
                            super::wells::Held::Still(next) => Some(next),
                            super::wells::Held::Follow => {
                                this.list.scroll_to_end();
                                None
                            }
                            super::wells::Held::Done => None,
                        };
                        if next != Some(held) {
                            this.collapse_room = next;
                            cx.notify();
                        }
                    });
                });
            });
        }
        let (link_base, pull_place) = (self.link_base(), self.pull_place());
        // (the reply still being written: the last block, while its agent works)
        let writing = self.current().is_some_and(|c| c.state == Some(SessionState::Working)).then(|| shown.len().saturating_sub(1));
        let place = client_core::linked_media::Place::picked(self.area.settings.rest.get("linked_media").and_then(serde_json::Value::as_str));
        let (login_card, replaces_error) = self.login_card(cx)
            .map_or((None, false), |(card, replaces)| (Some(card), replaces));
        let transcript = list(self.list.clone(), move |index, window, cx| super::lightbox::scope(well, || {
            // Each tiled transcript is laid out after the shell has traded
            // its active well back. Use the folder captured for this list.
            super::md_links::set_base(link_base.clone());
            frontend_gpui::link_pills::set_place(pull_place.clone());
            super::linked_media::enter(writing, place);
            let last = index + 1 == shown.len();
            let with_tail = |item: AnyElement, window: &mut Window, cx: &mut App| {
                match last.then(|| tail(window, cx)).flatten() {
                    Some(tail) => column().w_full().child(item).child(tail).into_any_element(),
                    None => item,
                }
            };
            if hidden_from.is_some_and(|from| index >= from) {
                return with_tail(div().into_any_element(), window, cx);
            }
            let Some(block) = shown.get(index) else {
                return div().into_any_element();
            };
            let found = |item: AnyElement, cx: &App| match &find {
                Some(find) => find.read(cx).mark(index, item, cx),
                None => item,
            };
            if can_revert && let Some(uuid) = own.get(&index).cloned() {
                let turn = std::sync::Arc::clone(block);
                let group = SharedString::from(format!("own-turn-{well}-{uuid}"));
                let weak = reverter.clone();
                let revert = move |window: &mut Window, cx: &mut App| {
                    let ChatBlock::User(text) = turn.as_ref() else { return };
                    let _ = weak.update(cx, |this, cx| {
                        this.activate_well(well, false, window, cx);
                        if this.active_well() == well && this.revert_targets.get(&index) == Some(&uuid) {
                            this.start_revert(uuid.clone(), text.clone(), window, cx);
                        }
                    });
                };
                let row = frontend_gpui::own_turn::own_turn(group, item_metrics.body, revert, window, cx, |button, window, cx| {
                    transcript_item_beside(
                        &item_skin, block, index, keys.get(index).copied().unwrap_or(index), &disclosed, &asks, &entity, item_metrics, dark,
                        Some(button), window, cx,
                    )
                });
                let row = found(row, cx);
                return with_tail(row, window, cx);
            }
            // Hide only the duplicate error. Queued turns still belong
            // below the last row, even when the sign-in card replaces it.
            let item = if replaces_error && index + 1 == shown.len() {
                div().into_any_element()
            } else {
                transcript_item(
                    &item_skin, block, index, keys.get(index).copied().unwrap_or(index), &disclosed, &asks, &entity, item_metrics, dark, window, cx,
                )
            };
            let item = found(item, cx);
            with_tail(item, window, cx)
        }))
        .flex_1()
        .min_h_0()
        .w_full()
        .pb(px(padding))
        .pt(px(8.));
        let working = (self.scene_busy && (self.voice.dictation.is_some() || self.voice.menu || self.jump_hold.is_some())) || self
            .current()
            .is_some_and(|chat| chat.state == Some(SessionState::Working));
        let border = theme.border;
        let glass = skin.look.glass.filter(|_| skin.scened());
        // (while the chat's empty the inside's left clear, a stage for the tree, and
        // the composer sits on glass; once it has something the inside is glass, the scene behind it)
        let home = glass.is_some() && self.history.blocks.is_empty();
        // (a skin without gutters: the chat no inset card, no edge or corners)
        let mut inside = column()
            .flex_1()
            .when(self.quad.is_none() && !skin.look.gutterless, |el| el.rounded(px(4.)).border_1())
            .overflow_hidden();
        inside = match glass {
            _ if home => inside.border_color(gpui::transparent_black()),
            Some(glass) => inside
                .border_color(hsla(glass.edge))
                .bg(theme.list.opacity(glass.pane)),
            None => inside.border_color(border).bg(theme.list),
        };
        let send_key = say(
            if cfg!(target_os = "macos") {
                "composer.send_key_mac"
            } else {
                "composer.send_key"
            },
            &[],
        );
        // (the box's send button, GTK's .composer-send: a button's 28 px square, filled as a plain button is; while
        // the chat works, Stop in its place, a destructive action's red tint behind the red stop: set_send_button)
        let stopping = working || if self.voice_here() {self.voice.controls.stopping} else {self.scene_busy};
        use baude_voice::MicPlacement;
        // (⌘↵ held in a busy chat: the same chip as a held Space, ↵ and Send now, filling: Shell::start_jump_hold)
        let hold = self.hold_hint(false, cx).or_else(|| {
            let (fill, grown) = self.jump_fill(window, cx)?;
            Self::hold_chip_of("baude/baude-return-symbolic.svg", "Send now", fill, grown, cx)
        });
        let holding = hold.is_some();
        // (voice is the active well's: another drawn shows its mic at rest)
        let dictating = !self.drawing_inactive && self.voice.draft_target.is_none() && !self.voice.dictating_meta
            && self.voice.dictation.as_ref().is_some_and(|d| d.listening());
        let capture = !self.drawing_inactive && (self.voice_here() || dictating || self.voice.scene_connection.is_some());
        let action = stopping || (!dictating && ((self.pending && !self.voice_here())
            || !self.composer.read(cx).value().trim().is_empty()
            || self.attachments.get(&self.box_key()).is_some_and(|items| !items.is_empty())));
        let placement = MicPlacement::composer(capture || (working && self.voice.menu && !self.voice.pick_meta), action, holding);
        let voice = placement == MicPlacement::Primary;
        let (button_side, _) = composer_corner::sizes(cx);
        let exhausted = self.context_exhausted();
        let end_lines: Vec<AnyElement> = match self.view.selected_chat.clone() {
            Some(item) => {
                let continuing = self.continuing.as_ref() == Some(&item);
                let cancelling = self.cancelling.as_ref() == Some(&item);
                self.end_lines()
                    .into_iter()
                    .enumerate()
                    .map(|(n, line)| {
                        let said = |text: String| div().text_color(theme.muted_foreground).child(text);
                        let line_row = row().gap(px(8.)).pb(px(6.)).items_center();
                        match line {
                            client_core::chat::EndLine::Cut if continuing => line_row
                                .child(gpui_kit::spinner::Spinner::new().small().color(theme.muted_foreground))
                                .child(said(say("cut_short.continuing", &[]))),
                            client_core::chat::EndLine::Cut => {
                                let message = say("cut_short.message", &[]);
                                let tip = say("cut_short.tip", &[("message", message.as_str().into())]);
                                let item = item.clone();
                                line_row.child(said(say("cut_short.line", &[]))).child(
                                    super::chat_line::line_button(("end-continue", n), say("common.continue", &[]))
                                        .tooltip(tip)
                                        .on_click(cx.listener(move |this, _, _, cx| this.continue_cut(item.clone(), cx))),
                                )
                            }
                            client_core::chat::EndLine::Resume(text) => {
                                let item = item.clone();
                                line_row.child(said(text)).child(
                                    super::chat_line::line_button(("end-cancel", n), say("common.cancel", &[]))
                                        .map(|b| gpui_kit::Disableable::disabled(b, cancelling))
                                        .on_click(cx.listener(move |this, _, _, cx| this.cancel_resume(item.clone(), cx))),
                                )
                            }
                        }
                        .into_any_element()
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        let chat_line = self.chat_line();
        let send = div()
            .id(if stopping { "stop" } else if voice { "voice" } else { "send" })
            .flex_shrink_0()
            .size(px(button_side))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .cursor_pointer()
            .map(|el| {
                if stopping {
                    el.bg(theme.danger.opacity(0.22))
                        .hover(|s| s.bg(theme.danger.opacity(0.32)))
                        .child(tinted("adwaita/media-playback-stop-symbolic.svg", theme.danger))
                        .tooltip(|window, cx| {
                            gpui_kit::tooltip::Tooltip::new(format!("{} · Hold Space for voice", say("composer.stop", &[]))).build(window, cx)
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.stop_turn(cx)))
                } else if voice {
                    let active = self.voice_here() || (self.voice.draft_target.is_none() && !self.voice.dictating_meta && self.voice.dictation.as_ref().is_some_and(|d| d.visible()));
                    let color = if self.receiving(false) { theme.primary } else { theme.muted_foreground };
                    let strength = if active && self.voice.call.as_ref().is_some_and(|c|c.hearing()) { self.voice.controls.pulse(cx.reduce_motion()) } else { 1. };
                    el.bg(color.opacity(0.14 * strength))
                        .hover(move |s| s.bg(color.opacity(0.22)))
                        .child(tinted("adwaita/audio-input-microphone-symbolic.svg", color.opacity(strength)))
                        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(if active { "Turn microphone off" } else { "Start voice · Hold to choose default" }).build(window, cx))
                        .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| this.voice_press(false,window,cx)))
                        .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.voice_release()))
                        .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.voice_release()))
                        .on_click(cx.listener(|this, _, _, cx| this.voice_click(cx)))
                } else if exhausted || chat_line.as_ref().is_some_and(|l| l.no_send()) {
                    // Keep the draft editable while sending is unavailable.
                    el.cursor_default().opacity(0.4).bg(theme.foreground.opacity(0.1)).child(tinted("baude/baude-return-symbolic.svg", theme.foreground))
                } else {
                    let tip = say("composer.send", &[("key", send_key.as_str().into())]);
                    el.bg(theme.foreground.opacity(0.1))
                        .hover(|s| s.bg(theme.foreground.opacity(0.15)))
                        .child(tinted("baude/baude-return-symbolic.svg", theme.foreground))
                        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                }
            });
        // (the box's +, GTK's flat list-add beside send: files picked in a dialog, attached: attachments.rs)
        let attach = div()
            .id("attach")
            .flex_shrink_0()
            .size(px(button_side))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.))
            .cursor_pointer()
            .hover(|s| s.bg(theme.foreground.opacity(0.1)))
            .child(tinted("adwaita/list-add-symbolic.svg", theme.foreground))
            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("attachments.attach_tip", &[])).build(window, cx))
            // (the box keeps the keyboard, as with a file's ✕)
            .on_mouse_down(gpui::MouseButton::Left, |_, window, _| window.prevent_default())
            .on_click(cx.listener(|this, _, window, cx| this.attach_dialog(window, cx)));
        // (the @ list's keys caught before the box's own: palette.rs)
        let work_mic = (placement == MicPlacement::Alongside).then(|| {
            let active=self.voice_here() || self.voice.dictation.is_some();
            let color=if self.receiving(false) {theme.primary} else {theme.muted_foreground};
            div().id("work-mic").size(px(button_side)).flex().items_center().justify_center()
                .rounded(px(8.)).cursor_pointer().bg(color.opacity(0.14))
                .child(tinted("adwaita/audio-input-microphone-symbolic.svg",color))
                .tooltip(move|w,cx|gpui_kit::tooltip::Tooltip::new(if active {"Turn microphone off"} else {"Start voice · Hold to choose · Hold Space to dictate (⇧ to send by itself)"}).build(w,cx))
                .on_mouse_down(gpui::MouseButton::Left,cx.listener(|this,_,w,cx|this.voice_press(false,w,cx)))
                .on_mouse_up(gpui::MouseButton::Left,cx.listener(|this,_,_,_|this.voice_release()))
                .on_mouse_up_out(gpui::MouseButton::Left,cx.listener(|this,_,_,_|this.voice_release()))
                .on_click(cx.listener(|this,_,_,cx|this.voice_click(cx)))
        });
        let corner = Corner::default().line(window.rem_size() * 1.25).button(Some(attach)).chip(hold).button(work_mic)
            .button((!holding || working || voice).then_some(send));
        // (over the buttons, on no one of them: whichever is there while it's open)
        let picker = (self.voice.menu && !self.voice.pick_meta && !self.drawing_inactive).then(|| {
            div().absolute().bottom(px(button_side)).right_0().child(
                deferred(anchored().anchor(Anchor::BottomRight).snap_to_window_with_margin(px(8.))
                    .child(self.voice_picker(cx))).with_priority(2)
            )
        });
        let composer = self
            .at_keys(row(), cx)
            .id("composer")
            .key_context("BaudeComposer")
            .capture_key_up(cx.listener(|this, ev: &gpui::KeyUpEvent, window, cx| {
                if matches!(ev.keystroke.key.as_str(), "enter" | "kp_enter" | "numpad_enter") {
                    this.key_up_jump(window, cx);
                }
            }))
            .on_modifiers_changed(cx.listener(|this, ev: &gpui::ModifiersChangedEvent, window, cx| {
                if !ev.modifiers.secondary(cx) {
                    this.key_up_jump(window, cx);
                }
            }))
            .items_end()
            .gap(px(6.))
            // (files dropped on the box attached; an image or files pasted attached rather than pasted as text)
            .drag_over::<gpui::ExternalPaths>(|s, _, _, cx| s.border_color(cx.theme().ring))
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.attach_paths(paths.paths().to_vec(), cx);
            }))
            .capture_action(cx.listener(|this, _: &gpui_kit::input::Paste, window, cx| {
                if this.paste_attach(cx) || this.paste_html(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .pl(px(10.))
            .pr(px(4.))
            .py(px(4.))
            .rounded(px(metrics.composer))
            .border_1()
            .map(|el| {
                let css = skin.css(&[FRAME, INSIDE, Node::new("box", &["composer-box"])]);
                if !home && !css.is_empty() {
                    return skin.dress(el, &css);
                }
                match glass.filter(|_| home) {
                    Some(glass) => el.border_color(hsla(glass.edge)).bg(hsla(glass.fill)),
                    // (GTK's .composer-box is a .card: Adwaita's card fill, edged with the rule, as every card is)
                    None => el
                        .border_color(frontend_gpui::theme::token_or("baude.rule", theme.input, cx))
                        .bg(frontend_gpui::theme::token_or("libadwaita.card_bg_color", theme.list, cx)),
                }
            })
            .relative()
            .child(div().flex_1().min_w_0().child(self.voice_field(false, &corner, window, cx)))
            .child(corner.over(cx).children(picker));
        let attached = self.attach_strip(metrics.card, cx);
        let at_list = self.at_list_view(window, cx).or_else(|| self.slash_list_view(window, cx));
        let chip = |text: String| host_chip(text, metrics.caption * 0.85, &theme);
        let host = self
            .view
            .selected_chat
            .as_ref()
            .and_then(|chat| self.frame.hosts.iter().find(|h| h.remote == chat.host))
            .map(|h| h.name.clone())
            .unwrap_or_else(|| say("senders.local", &[]));
        let cwd = self
            .current()
            .and_then(|chat| chat.cwd.clone().flatten())
            .or_else(|| self.new_folder_elsewhere())
            .or(self.cwd.clone())
            .unwrap_or_default();
        let cwd = desktop::pretty_path(&cwd, self.home.as_deref());
        let cost = self.history.cost;
        let context = self
            .current()
            .and_then(|chat| chat.context.as_ref()?.as_ref());
        // (as GTK's, from client-core: the count, the share used, and the tooltip; the model's window till the
        // session says: P239-1, P286-1)
        let model = self.requested_model();
        let meter = context_meter(context, model.as_deref(), "context-meter", metrics, cx);
        // (the working dots, as GTK's: client_core::dots; drawn again each step while they move)
        let call_running = self.history.has_unanswered_call();
        let shown = self.network.read(|app| {
            self.dots.borrow_mut().read(app, self.view.selected_chat.as_ref(), call_running)
        });
        #[cfg(feature = "snapshot")]
        let shown = if self.scene_next_turn { client_core::dots::DotsClock::next_turn_scene() } else { shown };
        self.tick_dots(shown, cx);
        let dots = frontend_gpui::ui::dots_row(shown, cx);
        let mut details = self.mode_notices();
        if let Some(error) = self.unread().or_else(|| self.failure.clone()) {
            // (a start on the host picked that failed: said quietly, as a host's state is)
            details.insert(0, (error, !self.pick_failed()));
        }
        let status = row()
            .min_h(px(26.))
            .flex_shrink_0()
            .gap(px(12.))
            .px(px(2.))
            .text_size(px(metrics.caption))
            // (a skin's "status": "accent" (Claude's): its words in the theme's accent, not dimmed)
            // (the accent as words are drawn in it: the theme's accent_color, not its primary buttons' fill, which a
            // theme may make ink)
            .text_color(if skin.look.status.as_deref() == Some("accent") {
                frontend_gpui::accent::status_text(cx)
            } else {
                theme.muted_foreground
            })
            .child(dots)
            .child(chip(host))
            // (the folder: click to work in another, as ☰'s Open folder did: change_folder)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .child(
                        // (hovered, a pill hugging its words: ~ a small round one)
                        div()
                            .id("chat-folder")
                            .min_w_0()
                            .max_w_full()
                            .truncate()
                            .px(px(6.))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme.foreground).bg(theme.foreground.opacity(0.08)))
                            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("sidebar.open_folder_tip", &[])).build(window, cx))
                            .on_click(cx.listener(|this, _, window, cx| this.change_folder(window, cx)))
                            .child(cwd),
                    ),
            )
            // (what runs in the background, the panel a click away: update_tasks_indicator)
            .when_some(
                client_core::side_panel::running_line(&self.running_tasks()),
                |el, (said, tip)| {
                    // (cut short as the chat narrows, well before the cost and the context meter are, its cog and count
                    // kept: they and the button's 9 px at each side and its border)
                    let size = metrics.caption * 0.9;
                    let least = client_core::side_panel::running_least(&said);
                    let least = super::prefs_kit::text_width(&least, size, gpui::FontWeight::BOLD, window).ceil() + 20.;
                    el.child(
                        flat("tasks-indicator")
                            .flex_shrink(50.)
                            .min_w(px(least))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(size))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .child(said),
                            )
                            .tooltip(tip)
                            .on_click(cx.listener(|this, _, _, cx| this.show_default_page(cx))),
                    )
                },
            )
            .when_some(self.voice.call.as_ref().filter(|_| self.voice_here()).and_then(|call| call.connection()).or(self.voice.scene_connection), |el, state| {
                el.child(div().flex_shrink_0()
                    .when(state == baude_voice::Connection::NoAudio, |s| s.text_color(theme.danger))
                    .child(state.label()))
            })
            .when(!details.is_empty(), |el| {
                el.child(column().min_w_0().children(details.into_iter().enumerate().map(|(index, (text, failed))| {
                    let color = if failed { theme.danger } else { theme.muted_foreground };
                    div().id(("chat-status-detail", index)).min_w_0().text_color(color).truncate().child(text.clone())
                        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(text.clone()).build(window, cx))
                })))
            })
            .child(div().flex_shrink_0().child(client_core::chat::cost_text(cost, model.as_deref())))
            .child(meter);
        // (a new chat's first message waiting in its queue is something in it: shown, not the greeting, BaudeInternal#787)
        let empty = self.history.blocks.is_empty() && !saying && queued_alone.is_none();
        let unplaced = self.unplaced_ask_cards(&self.chat_asks(), &self.shown, metrics, cx);
        // Find owns focus even while an empty chat is still loading.
        inside = inside
            .children(self.find.clone())
            .child(if empty {
                let greeting = skin.look.greets.then(|| {
                    let hour = jiff::Zoned::now().hour();
                    let words = say(
                        if hour < 12 {
                            "chat_greeting.morning"
                        } else if hour < 18 {
                            "chat_greeting.afternoon"
                        } else {
                            "chat_greeting.evening"
                        },
                        &[],
                    );
                    row()
                        .gap(px(14.))
                        .text_size(px(skin
                            .look
                            .welcome
                            .as_ref()
                            .map(|w| w.size)
                            .unwrap_or(40.)))
                        .when_some(skin.font("heading"), |el, f| el.font_family(f))
                        .children(
                            skin.welcome
                                .clone()
                                .map(|picture| img(picture).size(px(40.))),
                        )
                        .child(words)
                });
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .children(greeting)
                    .into_any_element()
            } else {
                column()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    // (a drag across paragraphs selects across them: chat_select.rs)
                    .child(
                        div()
                            .id("transcript")
                            .track_focus(&self.chat_focus)
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .flex_col()
                            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, ev, window, cx| this.chat_sel_down(ev, window, cx)))
                            // (a passage selected and right-clicked: its menu, Copy and Bookmark… (BaudeInternal#621))
                            .on_mouse_down(gpui::MouseButton::Right, cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                                if this.chat_sel_menu_at(ev.position, window, cx) {
                                    cx.stop_propagation();
                                }
                            }))
                            .on_mouse_move(cx.listener(|this, ev, window, cx| this.chat_sel_move(ev, window, cx)))
                            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, ev, _, cx| this.chat_sel_up(ev, cx)))
                            // (let go of out of the chat (dragged past its edge): the drag over, its scrolling stopped)
                            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, ev, _, cx| this.chat_sel_up(ev, cx)))
                            .relative()
                            .child(self.with_pinned(transcript.into_any_element(), Some(well), metrics.body, cx))
                            .children(self.reading_older().then(|| older_spinner(cx)))
                            // (after the messages: what they've selected is known once they're painted)
                            .children(self.keep_sel_ends(window))
                            // (a right-click: Copy what's selected, Select All, as GTK's selectable text has them; a
                            // picture's own menu where it's on one)
                            .context_menu({
                                use gpui_kit::menu::PopupMenuItem;
                                let (me, me2) = (cx.entity().downgrade(), cx.entity().downgrade());
                                // (something selected: not its text gathered at each draw, only whether there is one)
                                let selected = self.chat_sel.is_some();
                                move |menu, _, _| {
                                    let (me, me2) = (me.clone(), me2.clone());
                                    menu.item(PopupMenuItem::new(say("common.copy", &[])).disabled(!selected).on_click(move |_, _, cx| {
                                        let _ = me.update(cx, |this, cx| this.chat_sel_copy(cx));
                                    }))
                                    .item(PopupMenuItem::new(say("common.select_all", &[])).on_click(move |_, _, cx| {
                                        let _ = me2.update(cx, |this, cx| this.chat_select_all(cx));
                                    }))
                                }
                            })
                            // (its scrollbar at its side, shown as it's scrolled or pointed at, as GTK's overlay scrollbar:
                            // every well's, a pane's too)
                            .child(
                                div().absolute().top_0().left_0().right_0().bottom_0().child(
                                    gpui_kit::scroll::Scrollbar::vertical(&self.list)
                                        .id("transcript-scrollbar")
                                        .scrollbar_show(gpui_kit::scroll::ScrollbarShow::Scrolling),
                                ),
                            ),
                    )
                    .children(queued_alone)
                    .into_any_element()
            })
            // (an ask no call shown waits on, as Codex's computer-use approvals: a card of its own at the chat's end, an
            // empty chat's too, never a chat waiting with nothing to press (owner, 2026-12-14))
            .children(unplaced)
            .child(
                column()
                    .flex_shrink_0()
                    .w_full()
                    .px(px(10.))
                    .pt(px(4.))
                    // (what's said at the chat's end till something's sent to it: cut short by a restart, when it
                    // resumes; a read-only chat's too)
                    // (at the left edge of the transcript's rows, as wide as their column: centred with Full-width text
                    // off, the window's width with it on; this column's own 10 taken off the rows' inset)
                    .when(!end_lines.is_empty() || login_card.is_some(), |c| {
                        c.child(
                            div().w_full().flex().justify_center().px(px((metrics.chat_h - 10.).max(0.))).child(
                                column()
                                    .w_full()
                                    .max_w(px(metrics.chat_max))
                                    .children(end_lines)
                                    // (the chat's sign-in: its host says it isn't signed in, or this window's sign-in
                                    // going on)
                                    .children(login_card),
                            ),
                        )
                    })
                    // (a call going on in another chat: which, a step back to it, and its end (BaudeInternal#667))
                    .children(self.voice_away(cx))
                    // (what's in the chat's way from outside it, one thing at a time: chat_line.rs)
                    .children(chat_line.map(|line| self.chat_line_row(line, metrics.caption, cx)))
                    // A host may be holding work from another member. Keep the
                    // reason visible across reconnects and alongside other errors.
                    .when_some(self.current().and_then(|chat| chat.delivery_hold.clone()), |c, why| {
                        c.child(div().px(px(10.)).pb(px(4.)).text_size(px(metrics.caption))
                            .text_color(theme.muted_foreground).child(why))
                    })
                    // (read-only by choice, or archived: no text box at all, ☰ → Read-only session)
                    .when(!self.read_only().0, |c| {
                        // (the conversation more than its model's window holds: said over the box, in plain grey)
                        c.when(exhausted, |c| {
                            c.child(div().px(px(10.)).pb(px(4.)).text_color(theme.muted_foreground).child(say("context_usage.exhausted", &[])))
                        })
                        .when_some(attached, |c, strip| c.child(div().pb(px(6.)).child(strip)))
                        .children(self.reply_bar(cx))
                        .child(composer)
                        .children(at_list)
                    })
                    // (a skin's "status": "quiet", the line under the composer dimmed ("accent": its words' colour, above))
                    .child(status.when(skin.look.status.as_deref() == Some("quiet"), |s| s.opacity(0.45))),
            );
        // (as narrow as the room it's given, whatever's in it (a status line, a bubble's buttons, a wide code line):
        // they clip at its edge, never hold it wider than its column, under the right panel (owner, 2026-12-14))
        div().flex().flex_1().min_h_0().min_w_0().child(inside)
    }
}

/// Adw.Clamp's size for its child given `width`: all of it up to `tighten`, then eased (cubic, out) up to `max`,
/// reached at four times the gap between them past `tighten`.
pub(super) fn clamp_width(width: f32, max: f32, tighten: f32) -> f32 {
    let lower = tighten.min(max);
    let amplitude = max.max(lower) - lower;
    if width <= lower || amplitude <= 0. {
        return width.min(lower.max(max));
    }
    let progress = ((width - lower) / (4. * amplitude)).clamp(0., 1.);
    lower + amplitude * (1. - (1. - progress).powi(3))
}

pub(super) fn filter_label(label: &str, count: usize) -> String {
    if count == 0 {
        label.to_owned()
    } else {
        format!("{label} ({count})")
    }
}

/// A chat's context meter (GTK's level bar): how much of the model's window it's used, the count over it, the tooltip
/// saying it; as the chat's status bar and Meta's draw it.
pub(super) fn context_meter(
    context: Option<&client_core::wire::types::ContextUsage>,
    model: Option<&str>,
    id: &'static str,
    metrics: Metrics,
    cx: &App,
) -> gpui::Stateful<Div> {
    let theme = cx.theme();
    let (meter_text, fraction, meter_tip) = client_core::chat::context_shown(context, model);
    let fraction = fraction as f32;
    div()
        .id(id)
        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(meter_tip.clone()).build(window, cx))
        .relative()
        .w(px(110.))
        .h(px(15.))
        .rounded(px(6.))
        .bg(theme.foreground.opacity(0.1))
        .overflow_hidden()
        .child(
            // (the fill a block with the trough's rounding of its own, GTK's levelbar block: GPUI's overflow clip
            // is square, so a bar growing right under it showed a square end)
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(relative(fraction))
                .rounded(px(6.))
                // (the accent a fifth darker, as the GTK window's level bar's block reads: #2f6ab3 for #3584e4)
                .bg({
                    let p = theme.primary.to_rgb();
                    gpui::Hsla::from(gpui::Rgba { r: p.r * 0.8, g: p.g * 0.8, b: p.b * 0.8, a: p.a })
                }),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(metrics.caption * 0.85))
                .text_color(theme.muted_foreground)
                .child(meter_text),
        )
}

impl Shell {
    /// The window drawn again a dots step on while dots move (one wait at a time).
    pub(super) fn tick_dots(&self, shown: client_core::dots::Dots, cx: &mut Context<Self>) {
        if shown.moving() && !self.dots_ticking.get() {
            self.dots_ticking.set(true);
            // (kept still, they're only looked at again for a turn gone quiet)
            let step = client_core::dots::STEP * if cx.reduce_motion() { 6 } else { 1 };
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(step).await;
                let _ = weak.update(cx, |this, cx| {
                    this.dots_ticking.set(false);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

fn menu_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Button {
    // (a row as tall as the sidebar's, room either side of its words, as GTK's dropdown lists have)
    flat(id)
        .label(label)
        .w_full()
        .h(px(32.))
        .px(px(10.))
        .justify_start()
        .when(selected, |button| button.selected(true))
}

/// The picture by a message from or to another chat, only when that
/// chat's a Bot (owner, 2026-12-14: "ONLY BOTS GET ICONS"): 18 px round, its picture as the left bar has it, its initials
/// till that's loaded, set into the page with the left bar's inset shade. Any other chat: none.
pub(super) fn sender_face(
    _shell: &gpui::WeakEntity<Shell>,
    name: Option<&str>,
    chat: Option<&client_core::state::HostItem>,
    bot: bool,
    _cx: &App,
) -> Option<AnyElement> {
    const FACE: f32 = 18.;
    let name = name.map(str::trim).filter(|n| !n.is_empty())?;
    // (read from what the window's left with the thread, not the window itself: this is drawn inside its own update
    // too (the side panel's transcript), where reading it would panic)
    let (is_bot, picture) = FACES.with_borrow(|faces| {
        let Some((network, pictures)) = faces.as_ref() else { return (false, None) };
        chat.map_or((false, None), |chat| {
            let (is_bot, stamp) = network.read(|app| {
                let b = app.session(chat).and_then(|s| s.bot.clone().flatten());
                (b.is_some(), b.and_then(|b| b.picture.flatten()).map(|p| p.to_string()))
            });
            (is_bot, stamp.and_then(|stamp| pictures.get(&(chat.host.clone(), chat.id.clone(), stamp)).cloned()))
        })
    });
    if !(is_bot || bot) {
        return None;
    }
    Some(match picture {
        Some(picture) => frontend_gpui::faces::shaded(
            img(picture).size_full().rounded_full().object_fit(gpui::ObjectFit::Cover),
            FACE,
        ),
        None => frontend_gpui::faces::initials(name, FACE),
    })
}

type Faces = Option<(client_core::network::Network, std::collections::BTreeMap<(String, String, String), std::sync::Arc<gpui::RenderImage>>)>;
thread_local! {
    /// The network and the Bots' pictures as the window last had them, for sender_face.
    static FACES: std::cell::RefCell<Faces> = const { std::cell::RefCell::new(None) };
}

/// The window's network and Bots' pictures left with the thread for sender_face (as its pictures come).
pub(super) fn keep_faces(network: &client_core::network::Network, pictures: &std::collections::BTreeMap<(String, String, String), std::sync::Arc<gpui::RenderImage>>) {
    FACES.with_borrow_mut(|f| *f = Some((network.clone(), pictures.clone())));
}

/// Keep the transcript and copy source intact. Only decorate links in prose: an artifact's address reads as its title
/// (what it is, till that's known), a link with words of its own as them, each with ↗.
fn artifact_links<'a>(text: &'a str, publications: &client_core::history::Publications) -> std::borrow::Cow<'a, str> {
    use client_core::side_panel::artifacts::{address, links, may_link, unnamed};
    use pulldown_cmark::{Event, LinkType, Parser, Tag, TagEnd};
    if !may_link(text) {
        return text.into();
    }
    let titled = |url: &str| {
        let title = publications.values().rev().filter(|(_, info)| info.url == url)
            .find_map(|(_, info)| info.title.as_ref().filter(|t| !t.trim().is_empty()).cloned()).unwrap_or_else(|| unnamed(url));
        let mut label = String::from("[");
        for ch in title.chars() {
            if ch.is_ascii_punctuation() {
                label.push('\\');
            }
            label.push(if ch.is_control() { ' ' } else { ch });
        }
        label + " ↗](" + url + ")"
    };
    let mut out = String::new();
    let mut next = 0;
    let mut replace = |range: std::ops::Range<usize>, with: &str| {
        out.push_str(&text[next..range.start]);
        out.push_str(with);
        next = range.end;
    };
    let mut skip = 0usize;
    // (the artifact's link being read: its address, whether its words name it too ("[words]", its address elsewhere), and
    // where its own words are)
    let mut link: Option<(String, bool, Option<std::ops::Range<usize>>)> = None;
    for (event, range) in Parser::new(text).into_offset_iter() {
        if let (Some((_, _, words)), false) = (&mut link, matches!(event, Event::End(TagEnd::Link))) {
            *words = Some(words.as_ref().map_or(range.start, |w| w.start)..range.end.max(words.as_ref().map_or(0, |w| w.end)));
        }
        match event {
            Event::Start(Tag::Link { dest_url, link_type, .. }) => {
                if skip == 0 {
                    let named = matches!(link_type, LinkType::Shortcut | LinkType::Collapsed);
                    link = address(&dest_url).map(|url| (url.to_owned(), named, None));
                }
                skip += 1;
            }
            Event::End(TagEnd::Link) => {
                skip = skip.saturating_sub(1);
                if let Some((url, named, words)) = link.take() {
                    match words.filter(|w| address(&text[w.clone()]) != Some(&url)) {
                        // ("[words][]": its range may stop before the "[]")
                        Some(words) if named => {
                            let end = range.end + if text[range.clone()].ends_with("[]") || !text[range.end..].starts_with("[]") { 0 } else { 2 };
                            replace(range.start..end, &format!("[{} ↗]({url})", &text[words]));
                        }
                        Some(words) => replace(words.end..words.end, " ↗"),
                        None => replace(range, &titled(&url)),
                    }
                }
            }
            Event::Start(Tag::Image { .. } | Tag::CodeBlock(_)) => skip += 1,
            Event::End(TagEnd::Image | TagEnd::CodeBlock) => skip = skip.saturating_sub(1),
            Event::Text(_) if skip == 0 => {
                // (read to its line's end: an address may go on past an underscore, which ends the piece)
                let line = text[range.end..].find('\n').map_or(text.len(), |n| range.end + n);
                for (at, url) in links(&text[range.start..line]).take_while(|(at, _)| range.start + at.start < range.end) {
                    let (start, end) = (range.start + at.start, range.start + at.end);
                    if !text[..start].ends_with(|c: char| c.is_alphanumeric() || "/=?&".contains(c))
                        && !text[end..].starts_with(['/', '?', '#', '%'])
                    {
                        replace(start..end, &titled(url));
                    }
                }
            }
            _ => {}
        }
    }
    if next == 0 {
        return text.into();
    }
    out.push_str(&text[next..]);
    out.into()
}

#[test]
fn artifact_labels_skip_code_and_keep_the_actual_destination() {
    let url = "https://claude.ai/artifact/abc";
    let input = format!("See {url}. [{url}]({url}) <{url}> `{url}`");
    let label = format!("[Claude artifact ↗]({url})");
    assert_eq!(artifact_links(&input, &Default::default()), format!("See {label}. {label} {label} `{url}`"));
    use client_core::side_panel::artifacts::Artifact;
    let known = Artifact { url: url.into(), title: Some("Week 1".into()), ..Default::default() };
    let later = Artifact { url: url.into(), ..Default::default() };
    let publications = std::sync::Arc::new([(0, (None, known)), (1, (None, later))].into());
    assert_eq!(artifact_links(url, &publications), format!("[Week 1 ↗]({url})"));
    // (a link with words of its own keeps them)
    assert_eq!(artifact_links(&format!("**[See *the* week]({url})**."), &publications), format!("**[See *the* week ↗]({url})**."));
    for named in ["[Mine]", "[Mine][]"] {
        assert_eq!(artifact_links(&format!("{named}.\n\n[Mine]: {url}"), &publications), format!("[Mine ↗]({url}).\n\n[Mine]: {url}"));
    }
}

#[test]
fn a_sites_links_read_as_an_artifacts_do() {
    use client_core::side_panel::artifacts::Artifact;
    let url = "https://garden-planner-12.example-0001.chatgpt.site";
    let none = Default::default();
    assert_eq!(artifact_links(&format!("Up at {url}."), &none), format!("Up at [ChatGPT Site ↗]({url})."));
    let known = Artifact { url: url.into(), title: Some("Garden planner".into()), ..Default::default() };
    let known = std::sync::Arc::new([(0, (None, known))].into());
    assert_eq!(artifact_links(&format!("{url}/, <{url}/>"), &known), format!("[Garden planner ↗]({url}), [Garden planner ↗]({url})"));
    // (a page within it is a link like any other: which page it is would be lost)
    for as_is in [format!("{url}/beds.html"), format!("{url}/@ana"), format!("{url}/\\_ana"), format!("[the beds]({url}/beds.html)"), format!("`{url}`")] {
        assert_eq!(artifact_links(&as_is, &known), as_is);
    }
}

/// What the views of messages just sent are kept by, apart from the chat's own blocks' (Shell::rekey) and Meta's.
pub(super) const SAID_KEYS: usize = 1 << 47;

#[allow(clippy::too_many_arguments)]
pub(super) fn transcript_item(
    skin: &Skin,
    item: &ChatBlock,
    index: usize,
    key: usize,
    disclosed: &BTreeSet<(String, bool)>,
    asks: &super::tool_cards::Asks,
    shell: &gpui::WeakEntity<Shell>,
    metrics: Metrics,
    dark: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    transcript_item_beside(skin, item, index, key, disclosed, asks, shell, metrics, dark, None, window, cx)
}

/// transcript_item, beside: drawn just left of a message of yours, level with its foot (its
/// ⟳), the bubble against the chat's right edge as every other's.
#[allow(clippy::too_many_arguments)]
pub(super) fn transcript_item_beside(
    skin: &Skin,
    item: &ChatBlock,
    index: usize,
    // (what its Markdown views are kept by: the block itself (block_key), so neither an older page coming in in front
    // nor a newer block at the end hands each block another's view to parse again)
    key: usize,
    disclosed: &BTreeSet<(String, bool)>,
    asks: &super::tool_cards::Asks,
    shell: &gpui::WeakEntity<Shell>,
    metrics: Metrics,
    dark: bool,
    mut beside: Option<AnyElement>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    // (what your messages, another chat's and an answer's are filled with: the bubble their text's in)
    let bubble = skin.css(&[FRAME, INSIDE, Node::new("box", &["user-bubble"])]);
    let sent = theme.foreground.opacity(0.08);
    let mine = theme.primary.opacity(0.15);
    let over = match item {
        ChatBlock::User(text) if client_core::sender::said_by(text).is_some() => Some(sent),
        ChatBlock::User(_) | ChatBlock::InboxReply(_) => Some(bubble.background_color.map_or(mine, frontend_gpui::skin::hsla)),
        _ => None,
    };
    let markdown_as = |id: gpui::ElementId, text: &str, window: &mut Window, cx: &mut App| {
        // (how it looks is every view's: gpui_kit's TextViewStyle)
        let mut refinement = gpui::StyleRefinement::default();
        // (as tall as its lines, up to code_max; past that it scrolls inside)
        refinement.max_size.height = Some(px(metrics.code_max).into());
        refinement.overflow.y = Some(gpui::Overflow::Scroll);
        TextView::markdown(id, text.to_owned(), window, cx)
            // (selected with the rest of the chat, across paragraphs: chat_select.rs)
            .shared_selection(true)
            .links_from(super::md_links::find_in_chat).picture_lines(true)
            .style(TextViewStyle::default().code_block(refinement).over(over))
            .code_block_actions(move |block, _, cx| {
                // (as the theme is when it's drawn: the text keeps this from when it was first parsed, themes ago)
                let (mono, dim) = (cx.theme().mono_font_family.clone(), cx.theme().muted_foreground);
                let code = block.code();
                let id = SharedString::from(format!("copy:{:x}", frontend_gpui::ui::hash(&code)));
                row()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(dim)
                    .font_family(mono)
                    .children(block.lang().map(|lang| div().child(lang)))
                    .child(
                        div()
                            .id(id)
                            .cursor_pointer()
                            .child(icon("adwaita/edit-copy-symbolic.svg").text_color(dim))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    code.to_string(),
                                ))
                            }),
                    )
            })
    };
    let markdown = |id: &'static str, text: &str, window: &mut Window, cx: &mut App| {
        markdown_as((id, key).into(), text, window, cx)
    };
    let markdown_any =
        |id: gpui::ElementId, text: &str, window: &mut Window, cx: &mut App| markdown_as(id, text, window, cx).into_any_element();
    let cards = super::tool_cards::Ctx { skin, disclosed, asks, shell, index, key, metrics, markdown: &markdown_any };
    let item = match item {
        // (a message another chat or a task sent: its from line over it, grey, the tag hidden: client_core::sender,
        // as GTK's)
        ChatBlock::User(text) if let Some((sender, said)) = client_core::sender::said_by(text) => {
            let chat = sender.chat();
            let shell = shell.clone();
            let mut parts = sender.from_line().into_iter();
            let who = parts.next().unwrap_or_default();
            let mut heading = row()
                .min_w_0()
                .flex_wrap()
                .justify_end()
                .items_center()
                .gap(px(6.))
                .text_size(px(metrics.caption))
                .text_color(theme.muted_foreground)
                .children(sender_face(&shell, sender.name.as_deref().or(sender.bot.as_deref()), chat.as_ref(), sender.kind == "bot", cx));
            if let Some(chat) = chat {
                heading = heading.child(
                    div()
                        .id(("sender-chat", key))
                        .min_w_0()
                        .text_right()
                        .text_color(theme.link)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(who)
                        .on_click(move |_, window, cx| {
                            let _ = shell.update(cx, |this, cx| {
                                if this.network.read(|app| app.session(&chat).is_some()) {
                                    this.open_chat(chat.clone(), window, cx);
                                } else {
                                    this.toast(say("mesh_card.not_listed", &[]), cx);
                                }
                            });
                        }),
                );
            } else {
                heading = heading.child(div().text_right().child(who));
            }
            for part in parts {
                heading = heading.child(format!("· {part}"));
            }
            let bubble = column()
                .max_w(relative(0.86))
                .gap(px(4.))
                .rounded(px(metrics.bubble))
                .bg(theme.foreground.opacity(0.08))
                .px(px(12.))
                .py(px(8.))
                .child(heading);
            row().justify_end().child(super::tool_cards::message_body(
                bubble, &format!("sender:{key}"), said.trim(), &cards, window, cx,
            ))
        }
        // (what a chat started from outside was first asked: a dim heading over it, a rule under it, not yours)
        ChatBlock::StartPrompt { text, images } => {
            use frontend_gpui::chat_marks;
            let pictures = super::tool_cards::sent_each(images, chat_marks::THUMB, chat_marks::THUMB, &cards, cx);
            let said = markdown("start-prompt", text, window, cx).into_any_element();
            column().child(chat_marks::start_prompt(("start-prompt-box", key), pictures, said, metrics.body, window, cx))
        }
        ChatBlock::User(text) => row().justify_end().items_end().gap(px(6.)).children(beside.take()).child(
            skin.dress(
                div()
                    .max_w(relative(0.86))
                    .rounded(px(metrics.bubble))
                    .bg(mine)
                    .px(px(12.))
                    .py(px(8.)),
                &bubble,
            )
            .child(markdown("user", text, window, cx)),
        ),
        ChatBlock::Reply(text) => {
            let decorated = artifact_links(text, &asks.publications);
            let text = decorated.as_ref();
            // (in the skin's reply font where it names one: Claude's replies in its serif, as claude.ai sets them)
            let reply_font = skin.font("reply");
            // (the files it links shown with it, its text then drawn a piece at a time: linked_media)
            let pieces = super::linked_media::reply(
                text,
                index,
                key,
                shell,
                &mut |n, piece, cx| {
                    let key = frontend_gpui::ui::hash(&(key, n)) as usize;
                    let names = super::side_panel::signal::names(piece, shell, cx);
                    markdown_as(("reply", key).into(), piece, window, cx).names(names).into_any_element()
                },
                cx,
            );
            let said = match pieces {
                Some(pieces) => pieces.into_any_element(),
                None => {
                    let names = super::side_panel::signal::names(text, shell, cx);
                    markdown("reply", text, window, cx).names(names).into_any_element()
                }
            };
            column().when_some(reply_font, |el, f| el.font_family(f)).child(said)
        }
        // (the pictures sent with a message, on your side, as a tool's are drawn: tool_cards::sent_pictures)
        ChatBlock::Pictures(images) => row().justify_end().child(super::tool_cards::sent_pictures(images, &cards, cx)),
        ChatBlock::Thinking(text) => column()
            .opacity(0.62)
            .child(markdown("thinking", text, window, cx)),
        // (where Claude Code compacted the conversation: a quiet line between two rules saying
        // what it did (red if it failed), a spinner while it runs; its summary folded under it, made as it's opened)
        ChatBlock::Compaction(compaction) => {
            let key = super::copied_text::compaction_key(compaction);
            let summary = compaction.summary.as_ref().filter(|s| !s.is_empty()).map(|summary| {
                let tools = client_core::history::tools_said(&compaction.tools);
                fold(
                    say("compaction.summary", &[]),
                    (!tools.is_empty()).then_some(tools),
                    false,
                    key.clone(),
                    summary,
                    disclosed,
                    shell,
                    index,
                    metrics,
                    &markdown_any,
                    window,
                    cx,
                )
            });
            let open = (summary.is_some() && disclosed.contains(&(key.clone(), false))).then_some(key);
            column().child(frontend_gpui::chat_marks::compact_mark(index, compaction, summary, open, metrics.body, cx))
        }
        // (a background task's ending: one quiet line; red if it failed)
        ChatBlock::TaskNote(note) => div()
            .text_size(px(metrics.body * 0.85))
            .opacity(0.6)
            .when(note.failed, |el| el.text_color(theme.danger))
            .child(
                row()
                    .flex_wrap()
                    .child(div().font_weight(FontWeight::BOLD).child(note.what.clone()))
                    .child(div().min_w_0().child(gpui_kit::text::findable(
                        ("task-note", key), super::find::task_note(note),
                    ))),
            ),
        // (Claude Code's own event, a commit or push among them: one quiet line, a repository change's "Show in Git"
        // beside it, the Git page at its branch)
        ChatBlock::Note(note) if note.artifact_url.is_some() => {
            super::tool_cards::published(note.text.clone(), note.artifact_url.clone().unwrap(), &cards)
        }
        ChatBlock::Note(note) => {
            let git = note.git.clone();
            // (Claude not trusting the chat's folder: Trust This Folder beside it; once trusted, said so instead)
            let trust = note.trust.clone();
            let host = cards.asks.chat.as_ref().map(|c| c.host.clone()).unwrap_or_default();
            let trusted = trust.as_ref().and_then(|t| cards.asks.trusted.get(&super::tool_cards::trust_key(&host, &t.folder)).copied());
            let said = if trusted == Some(true) { say("chat_notes.trusted_next", &[]) } else { note.text.clone() };
            div().text_size(px(metrics.body * 0.85)).child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(div().min_w_0().opacity(0.6).child(gpui_kit::text::findable(("note", key), said)))
                    .when_some(trust.filter(|_| trusted != Some(true)), |el, ask| {
                        let (shell, asked) = (shell.clone(), trusted == Some(false));
                        el.child(
                            div()
                                .id(SharedString::from(format!("note-trust:{index}")))
                                .px(px(6.))
                                .rounded(px(4.))
                                .when(asked, |d| d.opacity(0.5))
                                .when(!asked, |d| {
                                    d.cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.1))).on_click(move |_, _, cx| {
                                        let ask = ask.clone();
                                        let _ = shell.update(cx, |this, cx| this.trust_folder(ask, cx));
                                    })
                                })
                                .child(say("chat_notes.trust", &[])),
                        )
                    })
                    .when_some(git, |el, git| {
                        let shell = shell.clone();
                        el.child(
                            div()
                                .id(SharedString::from(format!("note-git:{index}")))
                                .px(px(6.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme.foreground.opacity(0.1)))
                                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("signal.show_in_git_tip", &[])).build(window, cx))
                                .child(say("signal.show_in_git", &[]))
                                .on_click(move |_, _, cx| {
                                    let rev = (!git.branch.is_empty()).then(|| git.branch.clone());
                                    let folder = git.folder.clone();
                                    let _ = shell.update(cx, |this, cx| super::side_panel::signal::show_git(this, rev, None, folder, cx));
                                }),
                        )
                    }),
            )
        }
        // (a CI event and its like: folded under its title, quiet)
        ChatBlock::Fold { title, text } => column().child(fold(
            title.clone(),
            None,
            true,
            super::copied_text::fold_key(title, text),
            text,
            disclosed,
            shell,
            index,
            metrics,
            &markdown_any,
            window,
            cx,
        )),
        // (a run of calls folded into a line)
        ChatBlock::Tools(run) => column().child(super::tool_cards::run_view(run, &cards, window, cx)),
        // (an Inbox answer as its asker's told it: a card at the right as your messages are)
        ChatBlock::InboxReply(reply) => {
            let dim = theme.muted_foreground;
            // (in the bubble yours are in, dressed as the skin dresses it: .user-bubble.inbox-reply)
            let bubble = skin.dress(
                column()
                    .max_w(relative(0.86))
                    .gap(px(8.))
                    .rounded(px(metrics.bubble))
                    .bg(theme.primary.opacity(0.15))
                    .px(px(12.))
                    .py(px(8.)),
                &skin.css(&[FRAME, INSIDE, Node::new("box", &["user-bubble", "inbox-reply"])]),
            );
            row().justify_end().child(
                bubble
                    .when_some(reply.task.clone(), |el, task| {
                        el.child(
                            div()
                                .text_size(px(metrics.caption))
                                .text_color(dim)
                                .child(say("inbox_reply.task", &[("task", task.as_str().into())])),
                        )
                    })
                    .child(div().font_weight(FontWeight::BOLD).child(reply.title.clone()))
                    .when_some(reply.pressed.clone(), |el, pressed| {
                        el.child(
                            row()
                                .gap(px(8.))
                                .child(div().text_color(dim).child(say("inbox_reply.pressed", &[])))
                                .child(
                                    div()
                                        .px(px(10.))
                                        .py(px(3.))
                                        .rounded(px(8.))
                                        .bg(theme.foreground.opacity(0.1))
                                        .font_weight(FontWeight::BOLD)
                                        .child(pressed),
                                )
                                .when_some(reply.by.clone(), |el, by| {
                                    el.child(div().text_color(dim).child(say("inbox_reply.by", &[("bot", by.as_str().into())])))
                                }),
                        )
                    })
                    .when(!reply.fields.is_empty(), |el| {
                        el.child(column().gap(px(4.)).children(reply.fields.iter().map(|(name, value)| {
                            row()
                                .gap(px(14.))
                                .items_start()
                                .child(div().flex_shrink_0().text_color(dim).child(name.clone()))
                                .child(div().flex_1().min_w_0().child(value.clone()))
                        })))
                    })
                    .when_some(reply.wrote.clone(), |el, wrote| el.child(markdown("inbox-wrote", &wrote, window, cx)))
                    .when(reply.dismissed, |el| el.child(div().text_color(dim).child(say("inbox_reply.dismissed", &[]))))
                    .when_some(reply.the_ask.clone(), |el, ask| {
                        el.child(fold(
                            say("inbox_reply.the_ask", &[]),
                            None,
                            false,
                            super::copied_text::the_ask_key(&ask),
                            &ask,
                            disclosed,
                            shell,
                            index,
                            metrics,
                            &markdown_any,
                            window,
                            cx,
                        ))
                    }),
            )
        }
        // (what Claude Code says in place of a reply that didn't come: red, "API Error" bold, its text where a card's is)
        ChatBlock::ApiError(text) => {
            let (bold, rest) = match text.strip_prefix("API Error") {
                Some(rest) => (Some("API Error"), rest.to_owned()),
                None => (None, text.clone()),
            };
            row()
                .mx(px(11.))
                .flex_wrap()
                .text_color(theme.danger)
                .children(bold.map(|b| div().font_weight(FontWeight::BOLD).child(gpui_kit::text::findable(("api-error-kind", key), b))))
                .child(div().min_w_0().child(gpui_kit::text::findable(("api-error", key), rest)))
        }
        ChatBlock::Interrupted => div().opacity(0.6).text_size(px(metrics.body * 0.85)).child(say("chat_notes.interrupted", &[])),
        ChatBlock::Tool(tool) => column().child(super::tool_cards::tool_card(tool, &cards, window, cx)),
    };
    div()
        .w_full()
        .flex()
        .justify_center()
        .px(px(metrics.chat_h))
        .py(px(metrics.message / 2.))
        .child(gpui_kit::text::piece_block(Some(index)))
        .child(div().w_full().max_w(px(metrics.chat_max)).text_size(px(metrics.body)).child(item))
        .child(gpui_kit::text::piece_block(None))
        .into_any_element()
}

/// Something folded under its heading (Gtk.Expander's): a quiet line, its arrow › closed and ⌄ open; opened, its text
/// as Markdown under it, indented (compact.indent), made only while it's open. key: its open state's in disclosed.
#[allow(clippy::too_many_arguments)]
fn fold(
    heading: String,
    tip: Option<String>,
    quiet: bool,
    key: String,
    text: &str,
    disclosed: &BTreeSet<(String, bool)>,
    shell: &gpui::WeakEntity<Shell>,
    index: usize,
    metrics: Metrics,
    markdown: &super::tool_cards::Markdown<'_>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let open = disclosed.contains(&(key.clone(), false));
    let head = super::tool_cards::disclosure_head(
        format!("fold-head:{index}:{key}"), &key, open, theme.foreground, div().opacity(0.6).child(heading), shell, index,
    )
    .text_size(px(metrics.body * 0.85))
    .when_some(tip, |el, tip| {
        el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
    });
    // (quiet: all of it a note's size and grey, as GTK's .sysnote expander is; else only its heading)
    column()
        .w_full()
        .child(head)
        .when(open, |el| {
            el.child(
                div()
                    .pl(px(18.))
                    .pb(px(6.))
                    .when(quiet, |el| el.opacity(0.6).text_size(px(metrics.body * 0.85)))
                    .child(markdown(SharedString::from(format!("fold-body:{index}:{key}")).into(), text, window, cx)),
            )
        })
        .into_any_element()
}

/// At the chat's top while what's before it is on its way: over the chat, so nothing moves as it comes and goes.
fn older_spinner(cx: &App) -> gpui::Div {
    use gpui_kit::Sizable as _;
    let theme = cx.theme();
    div().absolute().top(px(8.)).left_0().right_0().flex().justify_center().child(
        div().p(px(6.)).rounded_full().bg(theme.list).border_1().border_color(theme.border)
            .child(gpui_kit::spinner::Spinner::new().small().color(theme.muted_foreground)),
    )
}

/// What's under a message on its way (going_under), in the chat's column.
fn under_row(under: gpui::Div, chat_h: f32, chat_max: f32) -> gpui::Div {
    div().w_full().flex().justify_center().px(px(chat_h)).child(div().w_full().max_w(px(chat_max)).child(under))
}

/// The messages queued while the agent works (GTK's chat::queued_turn): under the conversation,
/// grey, at the right as yours are, their Markdown kept; ✕, ↑ and ⟳ beside one with the pointer on it, round buttons
/// of one size, level with its last line.
#[allow(clippy::too_many_arguments)]
fn queued_turns(
    chat: &client_core::state::HostItem,
    held: &[client_core::held::Held],
    turns: &[client_core::wire::types::QueuedMessage],
    unanswered: &std::collections::BTreeMap<String, super::outgoing::Unconfirmed>,
    entity: &gpui::WeakEntity<Shell>,
    m: Metrics,
    chat_max: f32,
    bubble: f32,
    chat_v: f32,
    shown: bool,
    asleep: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let dim = theme.foreground.opacity(0.6);
    // (.revert-turn's 24 px, round; level with the bubble's last line: its padding at its foot and half a line up,
    // less half a button)
    const BUTTON: f32 = 24.;
    let pad = 8.;
    let line = f32::from(window.line_height()) * m.body / 14.;
    let lift = (pad + line / 2. - BUTTON / 2.).max(0.);
    let button = |id: SharedString, tip: String| {
        div()
            .id(id)
            .size(px(BUTTON))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .hover(|s| s.bg(theme.foreground.opacity(0.08)))
            .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
    };
    let icon = |path: &'static str| svg().path(path).size(px(12.)).text_color(dim);
    let mut col = column().w_full().pb(px((chat_v - m.message / 2.).max(0.)));
    // (what its host held for it, over what's queued: grey as a queued one, who it's from at its
    // top, ✕ and ↑ beside it with the pointer on it: P314-1, P333-1)
    for h in held {
        let group = SharedString::from(format!("held-{}", h.id));
        let (e1, e2) = (entity.clone(), entity.clone());
        let (c1, c2) = (chat.clone(), chat.clone());
        let (i1, i2) = (h.id.clone(), h.id.clone());
        let buttons = row()
            .gap(px(2.))
            .mb(px(lift))
            .when(!shown, |r| r.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
            .child(button(SharedString::from(format!("held-drop-{i1}")), say("held.delete", &[])).child(icon("adwaita/window-close-symbolic.svg")).on_click(move |_, _, cx| {
                let _ = e1.update(cx, |this, cx| this.held_drop(c1.clone(), i1.clone(), cx));
            }))
            .child(
                button(SharedString::from(format!("held-send-{i2}")), say("held.send", &[]))
                    .child(icon("lucide/arrow-up.svg").text_color(dim))
                    .on_click(move |_, _, cx| {
                        let _ = e2.update(cx, |this, cx| this.held_send(c2.clone(), i2.clone(), cx));
                    }),
            );
        let words = gpui_kit::text::TextView::markdown(SharedString::from(format!("held-text-{}", h.id)), h.said.clone(), window, cx).links_from(super::md_links::find_in_chat).picture_lines(true);
        let line_row = row()
            .group(group)
            .w_full()
            .justify_end()
            .items_end()
            .gap(px(6.))
            .child(buttons)
            .child(
                column()
                    .max_w(relative(0.86))
                    .gap(px(4.))
                    .text_size(px(m.body))
                    .rounded(px(bubble))
                    .bg(theme.foreground.opacity(0.07))
                    .text_color(theme.foreground.opacity(0.55))
                    .px(px(12.))
                    .py(px(pad))
                    .child(div().text_size(px(m.caption)).text_color(theme.muted_foreground).text_right().child(h.sender.from_line().join(" · ")))
                    .child(words),
            );
        col = col.child(
            div().w_full().flex().justify_center().px(px(m.chat_h)).py(px(m.message / 2.)).child(div().w_full().max_w(px(chat_max)).child(line_row)),
        );
    }
    for turn in turns {
        let group = SharedString::from(format!("queued-{}", turn.id));
        let (e1, e2, e3) = (entity.clone(), entity.clone(), entity.clone());
        let (c1, c2, c3) = (chat.clone(), chat.clone(), chat.clone());
        let (i1, i2, i3, text) = (turn.id.clone(), turn.id.clone(), turn.id.clone(), turn.text.clone());
        let buttons = row()
            .gap(px(2.))
            .mb(px(lift))
            // (shown in the queued scene, as GTK's: the shot shows them)
            .when(!shown, |r| r.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
            .child(button(SharedString::from(format!("queued-drop-{i1}")), say("chat_turns.queued_delete", &[])).child(icon("adwaita/window-close-symbolic.svg")).on_click(move |_, _, cx| {
                let _ = e1.update(cx, |this, cx| this.queue_change(c1.clone(), super::QueueChange::Drop(i1.clone()), cx));
            }))
            .child(
                button(SharedString::from(format!("queued-send-{i2}")), say("chat_turns.queued_send_now", &[]))
                    .child(icon("lucide/arrow-up.svg").text_color(dim))
                    .on_click(move |_, _, cx| {
                        let _ = e2.update(cx, |this, cx| this.queue_change(c2.clone(), super::QueueChange::SendNow(i2.clone()), cx));
                    }),
            )
            .child(button(SharedString::from(format!("queued-edit-{i3}")), say("chat_turns.queued_edit", &[])).child(icon("adwaita/view-refresh-symbolic.svg")).on_click(move |_, window, cx| {
                let _ = e3.update(cx, |this, cx| {
                    // (still on its way out of here: back whole, with words of it still to come)
                    if this.take_back(&i3, cx) { return; }
                    // (put back in the box, after what's typed there)
                    let typed = this.composer.read(cx).value().to_string();
                    let active = this.voice.dictation.as_mut().filter(|_| this.voice.draft_target.is_none() && !this.voice.dictating_meta);
                    let put = baude_voice::Dictation::restore(active, &typed, &text);
                    let composer = this.composer.clone();
                    composer.update(cx, |input, cx| {
                        let end = put.len();
                        input.set_value(put, window, cx);
                        input.set_cursor(end, window, cx);
                        gpui::Focusable::focus_handle(input, cx).focus(window, cx);
                    });
                    this.queue_change(c3.clone(), super::QueueChange::Drop(i3.clone()), cx)
                });
            }));
        let words = gpui_kit::text::TextView::markdown(SharedString::from(format!("queued-text-{}", turn.id)), turn.text.clone(), window, cx).links_from(super::md_links::find_in_chat).picture_lines(true);
        let line_row = row()
            .group(group)
            .w_full()
            .justify_end()
            .items_end()
            .gap(px(6.))
            // (none on one its host hasn't confirmed: they're its host's to do, and it's still being sent)
            .when(!unanswered.contains_key(&turn.id), |r| r.child(buttons))
            // (held for its subscription, disabled or used up: a muted zzz beside it, as an offline chat's cloud)
            .when(asleep, |el| {
                el.child(
                    div()
                        .id(SharedString::from(format!("queued-asleep-{}", turn.id)))
                        .mb(px(pad))
                        .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("chat_turns.queued_asleep", &[])).build(window, cx))
                        .child(svg().path("baude/baude-sleeping-symbolic.svg").size(px(16.)).text_color(theme.muted_foreground)),
                )
            })
            .child(
                column()
                    .max_w(relative(0.86))
                    .gap(px(4.))
                    .text_size(px(m.body))
                    .rounded(px(bubble))
                    .bg(theme.foreground.opacity(0.07))
                    .text_color(theme.foreground.opacity(0.55))
                    .px(px(12.))
                    .py(px(pad))
                    // (another chat's, or a task's: who it's from, as it'll say once it's sent)
                    .when_some(turn.sender.as_ref().and_then(Option::as_ref), |el, from| {
                        let from = client_core::held::sender_of(from).from_line().join(" · ");
                        el.child(div().text_size(px(m.caption)).text_color(theme.muted_foreground).text_right().child(from))
                    })
                    .child(words),
            );
        // (each in the chat's column, as far from the one above as two sent messages are: C-20)
        col = col.child(
            div().w_full().flex().justify_center().px(px(m.chat_h)).py(px(m.message / 2.)).child(div().w_full().max_w(px(chat_max)).child(line_row)),
        );
        if let Some(why) = unanswered.get(&turn.id) {
            col = col.children(super::outgoing::going_under(&[], Some(why), entity, cx).map(|under| under_row(under, m.chat_h, chat_max)));
        }
    }
    col.into_any_element()
}

/// A sidebar card's rows on their paper: a Bot's with its look's trims (Skin::bot_card), else the kind's card.
fn dress(skin: &super::skin::Skin, kind: &str, key: &str, rows: Vec<AnyElement>, bot: Option<baude_theme::skin::BotLook>) -> Div {
    match bot {
        Some(look) => skin.bot_card(look, key, column().children(rows)),
        None => skin.card(kind, key, false, column().children(rows)),
    }
}

/// A host's name as the chat's pill bottom left has it (GTK's .host-tag.chat-host.mono): monospace, in a faint
/// rounded box; ⌘⇧F's hits draw their host so too.
pub(super) fn host_chip(text: String, size: f32, theme: &gpui_kit::Theme) -> gpui::Div {
    div()
        .px(px(5.))
        .rounded(px(4.))
        .bg(theme.foreground.opacity(0.08))
        .font_family(theme.mono_font_family.clone())
        .text_size(px(size))
        .child(text)
}

/// Whether the header bar is drawn apart from the window's ground (its own gradient or picture, or a colour plainly
/// not the ground's: IceWM's grey, XP's blue): the chat's well then kept a gap below it, as from the window's foot.
/// A bar the ground's own colour (the default's) runs on into it, and the well sits flush under it (owner,
/// 2026-12-17).
fn header_apart(skin: &Skin, ground: gpui::Hsla) -> bool {
    let bar = skin.css(&[FRAME, Node::new("headerbar", &[])]);
    if bar.background_image.as_ref().is_some_and(|layers| !layers.is_empty()) {
        return true;
    }
    // (as it shows: the bar's colour laid over the ground, a faint wash no colour of its own)
    bar.background_color.map(hsla).is_some_and(|c| {
        let (a, b) = (c.to_rgb(), ground.to_rgb());
        let shown = |x: f32, y: f32| x * a.a + y * (1. - a.a);
        [(shown(a.r, b.r) - b.r), (shown(a.g, b.g) - b.g), (shown(a.b, b.b) - b.b)].iter().any(|d| d.abs() > 0.02)
    })
}
