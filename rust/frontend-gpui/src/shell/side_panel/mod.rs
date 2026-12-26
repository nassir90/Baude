//! The side panel (schema/ui/SidePanel.region.json): a switcher over one page at a time, dressed
//! by the theme's skin (a shelf of presents, orbs). Which pages there are and which show is client_core::side_panel's;
//! each page is drawn by the module named for it here, its state kept in Side.

pub mod artifacts;
pub mod browser;
pub mod lists;
pub mod memory;
pub mod processes;
pub mod side_questions;
pub mod signal;
pub mod subagents;
pub mod tasks;
pub mod views;

use std::{rc::Rc, time::Instant};

use client_core::side_panel::{self as core, Page, RunningTask};
pub use frontend_gpui::side_pages::{Frame, files, git, widgets};
use frontend_gpui::side_pages::{self as frame, PanelHost, Tab, files::FilesPage, git::GitPage};
use gpui::{AnyElement, Context, Entity, InteractiveElement, IntoElement, KeyDownEvent, Styled, Window, px};

use super::{
    Shell,
    skin::Skin,
    view::Metrics,
};

/// Each page's state, kept while another page is shown.
pub struct Side {
    pub page: Page,
    pub memory: memory::State,
    pub browser: browser::State,
    pub tasks: tasks::State,
    pub subagents: subagents::State,
    pub processes: processes::State,
    pub side_questions: side_questions::State,
    pub artifacts: artifacts::State,
    pub files: Entity<FilesPage>,
    pub git: Entity<GitPage>,
    pub signal: signal::State,
    /// What Subagents, Processes, Side questions and Artifacts keep of each chat.
    pub lists: lists::Lists,
    /// What the scenes asked of the pages (--scene), for each page to act on once its data's in.
    pub scene: Vec<String>,
    /// The running:N:M scene's: what's said to run in the background, in place of the open chat's.
    pub scene_running: Option<Vec<RunningTask>>,
    /// The panel's place in the window: its width, slide and rule.
    pub frame: Frame,
}

impl Side {
    /// The panel on page, its Files and Git pages (views of their own: frontend_gpui::side_pages), what the scenes
    /// asked of its pages.
    pub fn new(page: Page, scene: Vec<String>, files: Entity<FilesPage>, git: Entity<GitPage>) -> Self {
        Self {
            page,
            memory: Default::default(),
            browser: Default::default(),
            tasks: Default::default(),
            subagents: Default::default(),
            processes: Default::default(),
            side_questions: Default::default(),
            artifacts: Default::default(),
            files,
            git,
            signal: Default::default(),
            lists: Default::default(),
            scene,
            scene_running: None,
            frame: Default::default(),
        }
    }
}

impl PanelHost for Shell {
    fn panel(&mut self) -> (&mut Frame, &mut bool) {
        (&mut self.side.frame, &mut self.view.side_panel_open)
    }
}

pub use frontend_gpui::side_pages::icon_path;

/// The icons of pages, in order: the shelf's presents are dealt over them.
pub fn icons(pages: &[Page]) -> Vec<gpui::SharedString> {
    pages.iter().copied().map(icon_path).collect()
}

impl Shell {
    /// The skin's presents dealt again over the pages shown when pages come or go
    /// (BaudeInternal#592).
    pub(super) fn deal_presents(&mut self) {
        let pages = core::pages(self.current(), self.reads_host());
        if pages != self.skin_pages {
            if self.skin.look.shelf.is_some() {
                self.skin = Rc::new(Skin::new(&self.package, &icons(&pages)));
            }
            self.skin_pages = pages;
        }
    }

    /// The panel's width in the window as it's drawn now (sliding: where the slide's got to; shut: 0), for what's laid
    /// out around it (the chat's column, the theme's scene framing).
    pub(super) fn panel_width_now(&self) -> f32 {
        self.side
            .frame
            .drawn(self.view.side_panel_open, Instant::now())
    }

    /// The panel shown on page.
    pub(super) fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        frontend_gpui::signal_ui::cancel_pick(self, cx);
        self.set_panel(true, cx);
        self.side.page = page;
        cx.notify();
    }

    /// The page the panel opens on when what opens it names none (the status bar's ⚙ button).
    pub(super) fn show_default_page(&mut self, cx: &mut Context<Self>) {
        let running =
            subagents::running(self) || self.running_tasks().iter().any(|task| task.subagent);
        self.show_page(core::default_page(running), cx);
    }

    /// What the open chat's agent runs in the background, for the status bar's button (its count and tooltip). The
    /// Subagents page may say its subagents' descriptions here.
    pub(super) fn running_tasks(&self) -> Vec<RunningTask> {
        if let Some(tasks) = &self.side.scene_running {
            return tasks.clone();
        }
        // (the subagents and processes the Subagents and Processes pages list, by their names; the listing's if the
        // chat's stream hasn't told of any)
        let listed = lists::chat_item(self)
            .and_then(|item| self.side.lists.chats.get(&item))
            .map(|chat| chat.work.running_tasks(self.current()))
            .unwrap_or_default();
        if !listed.is_empty() {
            return listed;
        }
        self.current().map(core::running_tasks).unwrap_or_default()
    }

    /// The panel slid open (at the width it opens at) or shut (SideSlide.set_shown), from wherever it's got to.
    pub(super) fn set_panel(&mut self, show: bool, cx: &mut Context<Self>) {
        frame::set_open(self, show, cx);
    }

    /// Ctrl+Alt+B: the panel opened on its default page, or shut (show_panel).
    pub(super) fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        if self.view.side_panel_open {
            self.set_panel(false, cx);
        } else {
            self.show_default_page(cx);
        }
    }

    /// The chat alone in the window (Ctrl+Shift+Enter, ☰ → Maximise), or the bars back as
    /// they were. A bar opened meanwhile ends it: then this maximises again, from how it is now.
    pub(super) fn toggle_maximised(&mut self, cx: &mut Context<Self>) {
        let shown = (self.sidebar, self.view.side_panel_open);
        match self.side.frame.maximised.take() {
            Some((sidebar, panel)) if !shown.0 && !shown.1 => {
                self.set_sidebar(sidebar, cx);
                self.set_panel(panel, cx);
            }
            _ => {
                self.side.frame.maximised = Some(shown);
                self.set_sidebar(false, cx);
                self.set_panel(false, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.set_sidebar(!self.sidebar, cx);
    }

    /// The window's keys for the panel, before the focused box has them: Ctrl+Alt+B (toggle). (Ctrl+Shift+Enter,
    /// Maximise, is the main menu's key binding: main_menu.rs.)
    pub(super) fn panel_keys(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.terminal.as_ref().is_some_and(|t| t.read(cx).over_window()) {
            return false;
        }
        if frame::is_sidebar_key(event) {
            self.toggle_sidebar(cx);
            true
        } else if frame::is_toggle_key(event) {
            self.toggle_panel(cx);
            true
        } else {
            false
        }
    }

    /// The panel's column as the window lays it out (its slide's frame asked for while it moves), with its rule, or
    /// None while it's shut. split: the width it shares with the chat.
    pub(super) fn side_panel_column(
        &mut self,
        split: f32,
        skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.side.frame.split = split;
        if !self.side.frame.scene_done {
            self.side.frame.scene_done = true;
            for ask in self.side.scene.clone() {
                match core::scene_width(&ask) {
                    Some(core::SceneWidth::Shut) => self.view.side_panel_open = false,
                    Some(core::SceneWidth::Narrowest) => {
                        self.side.frame.width = Some(core::width::LEAST as f32)
                    }
                    Some(core::SceneWidth::Widest) => {
                        self.side.frame.width = Some(self.side.frame.most())
                    }
                    Some(core::SceneWidth::Width(w)) => {
                        self.side.frame.width = Some(
                            (w as f32).clamp(core::width::LEAST as f32, self.side.frame.most()),
                        )
                    }
                    None => {}
                }
            }
        }
        let Some((drawn, full)) =
            self.side.frame.lay_out(self.view.side_panel_open, split, window)
        else {
            browser::visible(self, false, cx);
            return None;
        };
        let panel = self.side_panel(full, skin, metrics, window, cx);
        Some(frame::column_with_rule(self, drawn, panel, cx))
    }

    /// The window's root, taking the rule's drag and the panel's keys.
    pub(super) fn panel_frame_listeners(
        root: gpui::Div,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        frame::rule_listeners(root.id("window-root"), cx)
            .on_drag_move(cx.listener(|this, event: &gpui::DragMoveEvent<super::view::SidebarDrag>, window, cx| {
                this.sidebar_dragged(event, window, cx)
            }))
            .on_drop(cx.listener(|this, _: &super::view::SidebarDrag, _, cx| {
                this.sidebar_drag = None;
                cx.notify();
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.panel_keys(event, cx) {
                    cx.stop_propagation();
                }
            }))
    }

    /// The open chat's Files and Git pages given what they're drawn for: its folder, its host and session, how far
    /// it's gone.
    /// The page shown (Files or Git) given the open chat: only it, so the Files page asks the chat's host no git.
    fn show_chat_pages(&mut self, page: Page, panel_width: f32, skin: &Rc<Skin>, metrics: Metrics, cx: &mut Context<Self>) {
        let item = self.view.selected_chat.clone();
        let chat = self.current().cloned();
        let folder = chat
            .as_ref()
            .and_then(|c| c.cwd.clone().flatten())
            .or_else(|| self.cwd.clone())
            .or_else(|| Some(".".into()));
        let key = item.as_ref().map(|i| format!("{}\u{0}{}", i.host, i.id));
        let scene = self.side.scene.clone();
        if page == Page::Files {
            let elsewhere = item.filter(|i| !i.host.is_empty() && self.frame.local.as_deref() != Some(i.host.as_str())).map(|i| self.files_there(&i, cx));
            self.side.files.update(cx, |files, _| {
                files.elsewhere(elsewhere);
                files.show(key, folder, panel_width, metrics, &scene);
            });
            return;
        }
        let target = item.map(|item| client_core::side_panel::git::Target {
            host: item.host,
            session: Some(item.id),
            folder: chat.as_ref().and_then(|c| c.cwd.clone().flatten()),
        });
        let home = target.as_ref().and_then(|t| {
            self.network
                .read(|app| app.hosts.remotes.get(&t.host)?.info.as_ref()?.home.clone())
        });
        let shown = git::GitChat {
            revision: frontend_gpui::signal_ui::take_git_pick(self),
            target,
            went_on: chat.as_ref().map(|chat| {
                git::went_on((
                    chat.state.map(|s| s as u8),
                    chat.prompts.as_ref().and_then(|n| n.as_i64()),
                ))
            }),
            autofix: chat
                .as_ref()
                .is_some_and(|c| matches!(c.autofix, Some(Some(_)))),
            desktop: chat.as_ref().is_some_and(|c| c.desktop == Some(true)),
            home,
        };
        self.side.git.update(cx, |page, cx| {
            page.show(shown, panel_width, skin, metrics, &scene, cx)
        });
    }

    pub(super) fn side_panel(
        &mut self,
        panel_width: f32,
        skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // (the tasks-sample scene: the open chat taken for a Bot's, so its Tasks page is offered)
        let mut chat = self.current().cloned();
        if self.side.scene.iter().any(|s| s == "tasks-sample")
            && let Some(c) = chat.as_mut()
        {
            c.bot = Some(Some(client_core::wire::types::BotListing { name: "Release Bot".into(), since: None, picture: None }));
        }
        let reads = self.reads_host();
        let pages = core::pages(chat.as_ref(), reads);
        let shown = core::page_for(chat.as_ref(), self.side.page, reads);
        if self.current().is_some() {
            // (a page asked for before the chat's in, --page memory, say, kept till it's known)
            self.side.page = shown;
        }
        let tabs: Vec<Tab> = pages.iter().copied().map(frame::tab).collect();
        let at = pages.iter().position(|p| *p == shown).unwrap_or(0);
        let switcher = frame::switcher(
            self,
            &tabs,
            at,
            panel_width,
            skin,
            metrics,
            window,
            cx,
            move |this, index, cx| this.show_page(pages[index], cx),
        );
        browser::visible(self, shown == Page::Browser, cx);
        let body = match shown {
            Page::Memory => memory::render(self, skin, metrics, window, cx),
            Page::Browser => browser::render(self, skin, metrics, window, cx),
            Page::Tasks => tasks::render(self, skin, metrics, window, cx),
            Page::Subagents => subagents::render(self, skin, metrics, window, cx),
            Page::Processes => processes::render(self, skin, metrics, window, cx),
            Page::SideQuestions => side_questions::render(self, skin, metrics, window, cx),
            Page::Artifacts => artifacts::render(self, skin, metrics, window, cx),
            Page::Files => {
                self.show_chat_pages(Page::Files, panel_width, skin, metrics, cx);
                self.side.files.clone().into_any_element()
            }
            Page::Git => {
                self.show_chat_pages(Page::Git, panel_width, skin, metrics, cx);
                self.side.git.clone().into_any_element()
            }
            Page::Signal => signal::render(self, skin, metrics, window, cx),
        };
        let panel = frame::panel(panel_width, switcher, body, skin, cx);
        if shown == Page::Browser {
            // The default switcher already supplies the 4 px below its pill.
            let gap = if skin.switcher().is_none() { 0. } else { frontend_gpui::browser_pane::BAR_GAP };
            panel.gap(px(gap))
        } else {
            panel
        }
    }
}
