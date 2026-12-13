//! The side panel (sidepanel.SidePanel, schema/ui/SidePanel.region.json): a switcher over one page at a time, dressed
//! by the theme's skin (a shelf of presents, orbs). Which pages there are and which show is client_core::side_panel's;
//! each page is drawn by the module named for it here, its state kept in Side.

pub mod artifacts;
pub mod browser;
pub mod files;
pub mod git;
pub mod lists;
pub mod memory;
pub mod processes;
pub mod side_questions;
pub mod signal;
pub mod subagents;
pub mod tasks;
pub mod views;
pub mod widgets;

use std::{rc::Rc, time::Instant};

use client_core::{
    side_panel::{self as core, Page, RunningTask, slide::Slide, width},
    state::SettingsFile,
};
use gpui::{
    AnyElement, App, AppContext, Context, DragMoveEvent, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, ScrollHandle, StatefulInteractiveElement, Styled, Task,
    Window, div, img, prelude::FluentBuilder, px, relative,
};
use gpui_kit::ActiveTheme;

use super::{
    Shell,
    skin::{Skin, hsla},
    view::{Metrics, column, icon, row},
};

/// The panel's width before it's placed (the Python app's first width in the scenes' window).
pub const PANEL_WIDTH: f32 = 362.;
/// The least the chat beside the panel can be (what the Python chat's column measures: its composer's least): the
/// side bars stop there (P115).
pub const CHAT_LEAST: f32 = 276.;
/// The rule's grab: this far either side of it (GTK's paned handle).
const GRIP: f32 = 6.;

/// The panel's place in the window (baudewindow's split, panels.PaneSlide, windowdrafts.place_split and
/// split_dragged): its width, the width a drag left it (saved), its slide open or shut, a drag of its rule.
#[derive(Default)]
pub struct Frame {
    /// Its width while open (None: not placed yet, place_split's to say).
    pub width: Option<f32>,
    /// The width a drag of the rule gave it (settings panel_width): it opens at that.
    pub remembered: Option<f32>,
    /// Sliding open or shut: the width drawn meanwhile.
    pub slide: Option<Slide>,
    /// The split it's the end of, as last drawn: the window less the sessions sidebar.
    pub split: f32,
    /// A drag of the rule: where it started (the pointer's x, the panel's width), and whether it's dragged shut.
    pub drag: Option<(f32, f32)>,
    pub held_shut: bool,
    pub settings: Option<Rc<SettingsFile>>,
    save: Option<Task<()>>,
    /// The bars that were shown before Maximise (sidebar, panel).
    pub maximised: Option<(bool, bool)>,
    /// The scenes' asks of the panel itself done (--scene panel:…).
    pub scene_done: bool,
    /// The switcher's sideways scroll, and the page it last brought into view.
    pub switcher: ScrollHandle,
    in_view: Option<(Page, i32)>,
}

/// text cut short, its ellipsis after, to be at most width wide at size (Adw's narrow titles: "Subag…").
fn fit(window: &Window, text: &str, size: f32, width: f32) -> String {
    let style = window.text_style();
    let wide = |s: &str| {
        let run = style.to_run(s.len());
        f32::from(
            window
                .text_system()
                .shape_line(s.to_owned().into(), px(size), &[run], None)
                .width,
        )
    };
    if wide(text) <= width {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    (1..chars.len())
        .rev()
        .map(|n| format!("{}…", chars[..n].iter().collect::<String>().trim_end()))
        .find(|cut| wide(cut) <= width)
        .unwrap_or_else(|| "…".into())
}

/// What's dragged as the rule is.
struct RuleDrag;

struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Each page's state, kept while another page is shown.
#[derive(Default)]
pub struct Side {
    pub page: Page,
    pub memory: memory::State,
    pub browser: browser::State,
    pub tasks: tasks::State,
    pub subagents: subagents::State,
    pub processes: processes::State,
    pub side_questions: side_questions::State,
    pub artifacts: artifacts::State,
    pub files: files::State,
    pub git: git::State,
    pub signal: signal::State,
    /// What Subagents, Processes, Side questions and Artifacts keep of each chat.
    pub lists: lists::Lists,
    /// What the scenes asked of the pages (--scene), for each page to act on once its data's in.
    pub scene: Vec<String>,
    /// The panel's place in the window: its width, slide and rule.
    pub frame: Frame,
}

impl Frame {
    /// The settings file read for the width a drag left the panel.
    pub fn open_settings(&mut self) {
        if let Ok(file) = SettingsFile::open_default() {
            self.remembered = file.current().panel_width.map(|w| w as f32);
            self.settings = Some(Rc::new(file));
        }
    }

    /// The most the panel can be: what leaves the chat its least (P115).
    fn most(&self) -> f32 {
        width::most(self.split as i32, CHAT_LEAST as i32, width::LEAST) as f32
    }

    /// The width it opens at (place_split).
    fn placed(&self) -> f32 {
        width::open(
            self.split as i32,
            self.remembered.map(|w| w as i32),
            CHAT_LEAST as i32,
        ) as f32
    }

    /// Its width drawn now: sliding, where the slide's got to.
    fn drawn(&self, open: bool, now: Instant) -> f32 {
        match self.slide {
            Some(slide) => slide.at(now) as f32,
            // (dragged shut and still held: shut till it's let go, not open again once its slide's done)
            None if self.held_shut => 0.,
            None if open => self.width.unwrap_or(PANEL_WIDTH),
            None => 0.,
        }
    }
}

/// A page's icon as an asset path: its own where schema/icons has it, else its fallback (themed_icon).
pub fn icon_path(page: Page) -> &'static str {
    let (name, fallback) = page.icon();
    let path = |name: &str| format!("adwaita/{name}.svg");
    let pick = if crate::assets::icon(&path(name)).is_some() {
        name
    } else {
        fallback
    };
    Box::leak(path(pick).into_boxed_str())
}

/// The icons of pages, in order: the shelf's presents are dealt over them.
pub fn icons(pages: &[Page]) -> Vec<&'static str> {
    pages.iter().copied().map(icon_path).collect()
}

impl Shell {
    /// The skin's presents dealt again over the pages shown when pages come or go (themeskin.dress_shelf,
    /// BaudeInternal#592).
    pub(super) fn deal_presents(&mut self) {
        let pages = core::pages(self.current());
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
        if show == self.view.side_panel_open {
            return;
        }
        let now = Instant::now();
        let frame = &mut self.side.frame;
        let from = frame.drawn(self.view.side_panel_open, now);
        // (opened or shut by hand: a drag's hold let go of)
        frame.held_shut = false;
        frame.drag = None;
        self.view.side_panel_open = show;
        let to = if show {
            let width = frame
                .placed()
                .min(frame.most().max(width::OPEN_LEAST as f32));
            frame.width = Some(width);
            width
        } else {
            0.
        };
        frame.slide = Some(Slide::new(from as f64, to as f64));
        cx.notify();
    }

    /// Ctrl+Alt+B: the panel opened on its default page, or shut (show_panel).
    pub(super) fn toggle_panel(&mut self, cx: &mut Context<Self>) {
        if self.view.side_panel_open {
            self.set_panel(false, cx);
        } else {
            self.show_default_page(cx);
        }
    }

    /// The chat alone in the window (Ctrl+Shift+Enter, ☰ → Maximise: panels.toggle_maximised), or the bars back as
    /// they were. A bar opened meanwhile ends it: then this maximises again, from how it is now.
    pub(super) fn toggle_maximised(&mut self, cx: &mut Context<Self>) {
        let shown = (self.sidebar, self.view.side_panel_open);
        match self.side.frame.maximised.take() {
            Some((sidebar, panel)) if !shown.0 && !shown.1 => {
                self.sidebar = sidebar;
                self.set_panel(panel, cx);
            }
            _ => {
                self.side.frame.maximised = Some(shown);
                self.sidebar = false;
                self.set_panel(false, cx);
            }
        }
        cx.notify();
    }

    /// The window's keys for the panel, before the focused box has them: Ctrl+Alt+B (toggle). (Ctrl+Shift+Enter,
    /// Maximise, is the main menu's key binding: main_menu.rs.)
    pub(super) fn panel_keys(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let keys = &event.keystroke;
        let m = keys.modifiers;
        if (m.control || m.platform) && m.alt && !m.shift && keys.key == "b" {
            self.toggle_panel(cx);
            true
        } else {
            false
        }
    }

    /// The rule dragged (PaneSlide._drag_update): the panel follows, stopping at its least and the chat's; dragged on
    /// till it'd be SHUT wide it slides shut, and out again it slides back.
    fn rule_dragged(&mut self, event: &DragMoveEvent<RuleDrag>, cx: &mut Context<Self>) {
        let frame = &mut self.side.frame;
        let Some((x, from)) = frame.drag else {
            return;
        };
        let want = from + (x - f32::from(event.event.position.x));
        let now = Instant::now();
        let drawn = frame.drawn(true, now);
        match width::dragged(
            want as i32,
            frame.split as i32,
            CHAT_LEAST as i32,
            width::LEAST,
        ) {
            None if !frame.held_shut => {
                frame.held_shut = true;
                frame.slide = Some(Slide::new(drawn as f64, 0.));
            }
            None => {}
            Some(to) => {
                let to = to as f32;
                if frame.held_shut {
                    frame.held_shut = false;
                    frame.slide = Some(Slide::new(drawn as f64, to as f64));
                }
                frame.width = Some(to);
                if frame.slide.is_none() {
                    // (the width yours from now on, saved once the dragging stops: split_dragged)
                    frame.remembered = Some(to);
                    self.save_width_soon(cx);
                }
            }
        }
        cx.notify();
    }

    /// The drag's over (PaneSlide._drag_end): shut as it ended, it's closed, to open at the width it was.
    fn rule_dropped(&mut self, cx: &mut Context<Self>) {
        let frame = &mut self.side.frame;
        let Some((_, from)) = frame.drag.take() else {
            return;
        };
        if frame.held_shut {
            frame.held_shut = false;
            frame.width = Some(from);
            frame.remembered = Some(from);
            self.view.side_panel_open = false;
            self.save_width(from);
        }
        cx.notify();
    }

    fn save_width_soon(&mut self, cx: &mut Context<Self>) {
        self.side.frame.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(width::SAVE_AFTER_MS))
                .await;
            let _ = this.update(cx, |this, _| {
                if let Some(w) = this.side.frame.remembered {
                    this.save_width(w);
                }
            });
        }));
    }

    fn save_width(&self, w: f32) {
        if let Some(settings) = &self.side.frame.settings {
            if let Err(error) = settings.update(|s| s.panel_width = Some(f64::from(w.round()))) {
                eprintln!("baude: the panel's width not saved: {error}");
            }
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
        // (a drag of its rule let go of where no drop came (outside the window): ended as a drop would end it)
        // (only one holding it shut: a press on the rule before its drag's begun isn't one to end)
        if self.side.frame.held_shut && self.side.frame.drag.is_some() && !cx.has_active_drag() {
            self.rule_dropped(cx);
        }
        let now = Instant::now();
        let open = self.view.side_panel_open;
        let frame = &mut self.side.frame;
        frame.split = split;
        if frame.slide.is_some_and(|slide| slide.done(now)) {
            frame.slide = None;
        }
        if open {
            // (placed as it first shows; then kept where the chat has its least, as the window narrows)
            let (placed, most) = (frame.placed(), frame.most());
            let width = frame.width.get_or_insert(placed);
            *width = width.min(most).max(width::LEAST as f32);
        }
        if !frame.scene_done {
            frame.scene_done = true;
            for ask in self.side.scene.clone() {
                match core::scene_width(&ask) {
                    Some(core::SceneWidth::Shut) => self.view.side_panel_open = false,
                    Some(core::SceneWidth::Narrowest) => {
                        self.side.frame.width = Some(width::LEAST as f32)
                    }
                    Some(core::SceneWidth::Widest) => {
                        self.side.frame.width = Some(self.side.frame.most())
                    }
                    Some(core::SceneWidth::Width(w)) => {
                        self.side.frame.width =
                            Some((w as f32).clamp(width::LEAST as f32, self.side.frame.most()))
                    }
                    None => {}
                }
            }
        }
        let open = self.view.side_panel_open;
        let frame = &self.side.frame;
        if frame.slide.is_some() {
            window.request_animation_frame();
        } else if !open {
            browser::visible(self, false, cx);
            return None;
        }
        let drawn = frame.drawn(open, now);
        let full = frame.width.unwrap_or(PANEL_WIDTH).max(drawn);
        let panel = self.side_panel(full, skin, metrics, window, cx);
        // (the rule: dragged from GRIP either side of the panel's edge)
        let rule = div()
            .id("panel-rule")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-GRIP))
            .w(px(GRIP * 2.))
            .cursor_col_resize()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, _| {
                    let frame = &mut this.side.frame;
                    if frame.slide.is_none() {
                        frame.drag = Some((
                            f32::from(event.position.x),
                            frame.width.unwrap_or(PANEL_WIDTH),
                        ));
                    }
                }),
            )
            .on_drag(RuleDrag, |_, _, _, cx: &mut App| cx.new(|_| Nothing));
        Some(
            div()
                .relative()
                .flex_shrink_0()
                .h_full()
                .w(px(drawn))
                .child(div().size_full().overflow_hidden().child(panel))
                .child(rule)
                .into_any_element(),
        )
    }

    /// The window's root, taking the rule's drag and the panel's keys.
    pub(super) fn panel_frame_listeners(
        root: gpui::Div,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        root.id("window-root")
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<RuleDrag>, _, cx| {
                this.rule_dragged(event, cx)
            }))
            .on_drop(cx.listener(|this, _: &RuleDrag, _, cx| this.rule_dropped(cx)))
            .on_drag_move(cx.listener(|this, event: &DragMoveEvent<super::view::SidebarDrag>, window, cx| {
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

    /// The switcher scrolled so the page shown is in view as it's switched to or the panel's width changes: only as far
    /// as that takes, not at all if it's in view already (SidePanel.page_in_view, BaudeInternal#535).
    fn page_in_view(&mut self, pages: &[Page], shown: Page, panel_width: f32) {
        let frame = &mut self.side.frame;
        let key = (shown, panel_width.round() as i32);
        if frame.in_view == Some(key) {
            return;
        }
        let handle = &frame.switcher;
        let Some(index) = pages.iter().position(|page| *page == shown) else {
            return;
        };
        let (Some(item), view) = (handle.bounds_for_item(index), handle.bounds()) else {
            return; // (not laid out yet: next frame)
        };
        let at = -f32::from(handle.offset().x);
        let start = f32::from(item.left() - view.left());
        let stop = f32::from(item.right() - view.left());
        let end = f32::from(handle.max_offset().x);
        if let Some(to) = core::page_in_view(
            at as f64,
            f32::from(view.size.width) as f64,
            end as f64,
            start as f64,
            stop as f64,
        ) {
            handle.set_offset(gpui::point(px(-(to as f32)), px(0.)));
        }
        frame.in_view = Some(key);
    }

    pub(super) fn side_panel(
        &mut self,
        panel_width: f32,
        skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let kind = skin.switcher();
        let pages = core::pages(self.current());
        let shown = core::page_for(self.current(), self.side.page);
        if self.current().is_some() {
            // (a page asked for before the chat's in, --page memory, say, kept till it's known)
            self.side.page = shown;
        }
        // (its pages in a row that scrolls sideways once the panel's narrower than they are, the page shown kept in
        // view: they never hold the panel wide; P748)
        self.page_in_view(&pages, shown, panel_width);
        let mut switcher = row()
            .id("switcher")
            .w_full()
            .justify_between()
            .overflow_x_scroll()
            .track_scroll(&self.side.frame.switcher)
            .px(px(6.))
            .pt(px(2.))
            .pb(px(4.));
        for (index, page) in pages.iter().copied().enumerate() {
            let active = shown == page;
            let name = page.title();
            let path = icon_path(page);
            let words = || {
                column().items_center().line_height(relative(1.1)).children(
                    name.split_whitespace()
                        .map(|word| div().whitespace_nowrap().child(word.to_owned())),
                )
            };
            // (one line, cut short to an ellipsis when the button's too narrow for it: the narrow policy's titles; the
            // buttons share the row)
            let share = ((panel_width - 28.) / pages.len().max(1) as f32).max(32.);
            let fitted = fit(window, &name, metrics.caption * 0.88, share - 4.);
            let line = || div().whitespace_nowrap().child(fitted.clone());
            let face: AnyElement = match kind {
                Some("shelf") => {
                    let tag = skin.look.shelf.as_ref().unwrap();
                    column()
                        .items_center()
                        .children(skin.present(index).map(|p| {
                            img(p)
                                .h(px(if active { 50. } else { 46. }))
                                .mt(px(if active { 0. } else { 4. }))
                        }))
                        .child(
                            div()
                                .mt(px(3.))
                                .px(px(4.))
                                .rounded(px(3.))
                                .bg(hsla(tag.tag))
                                .border_1()
                                .border_color(hsla(tag.twine))
                                .text_color(hsla(tag.tag_ink).opacity(if active {
                                    1.
                                } else {
                                    0.75
                                }))
                                .when_some(skin.font("title"), |el, f| el.font_family(f))
                                .text_size(px(metrics.caption))
                                .max_w_full()
                                .child(div().truncate().child(name.clone())),
                        )
                        .into_any_element()
                }
                Some("orbs") => {
                    let ink = skin
                        .look
                        .orbs
                        .as_ref()
                        .map(|o| hsla(o.ink))
                        .unwrap_or(theme.foreground);
                    column()
                        .items_center()
                        .gap(px(3.))
                        .child(skin.orb(active, icon(path).text_color(ink).into_any_element()))
                        .child(
                            div()
                                .text_size(px(metrics.caption * 0.8))
                                .text_color(ink)
                                .text_center()
                                .child(words()),
                        )
                        .into_any_element()
                }
                _ => column()
                    .w_full()
                    .items_center()
                    .gap(px(2.))
                    .px(px(4.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .when(active, |el| el.bg(theme.foreground.opacity(0.1)))
                    .child(icon(path).text_color(theme.foreground))
                    .child(
                        div()
                            .text_size(px(metrics.caption * 0.88))
                            .max_w_full()
                            .child(line()),
                    )
                    .into_any_element(),
            };
            switcher = switcher.child(
                div()
                    .id(page.key())
                    // (as Adw's switcher: the buttons share the row, each at least as wide as its icon wants, or the
                    // shelf's present; the row scrolls once they can't)
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w(px(match kind {
                        Some("shelf") => 66.,
                        Some("orbs") => 56.,
                        _ => 32.,
                    }))
                    .flex()
                    .justify_center()
                    .child(face)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.side.page = page;
                        cx.notify();
                    })),
            );
        }
        let switcher = match kind {
            Some("shelf") => skin
                .shelf(div().w_full().child(switcher.pb(px(5.))))
                .into_any_element(),
            Some("orbs") => {
                let bar = skin.look.blob.as_ref().map(|b| b.bar).unwrap();
                div()
                    .mx(px(4.))
                    .rounded(px(26.))
                    .py(px(4.))
                    .bg(gpui::linear_gradient(
                        180.,
                        gpui::linear_color_stop(hsla(bar[0]), 0.),
                        gpui::linear_color_stop(hsla(bar[1]), 1.),
                    ))
                    .child(switcher)
                    .into_any_element()
            }
            _ => switcher.into_any_element(),
        };
        browser::visible(self, shown == Page::Browser, cx);
        let body = match shown {
            Page::Memory => memory::render(self, skin, metrics, window, cx),
            Page::Browser => browser::render(self, skin, metrics, window, cx),
            Page::Tasks => tasks::render(self, skin, metrics, window, cx),
            Page::Subagents => subagents::render(self, skin, metrics, window, cx),
            Page::Processes => processes::render(self, skin, metrics, window, cx),
            Page::SideQuestions => side_questions::render(self, skin, metrics, window, cx),
            Page::Artifacts => artifacts::render(self, skin, metrics, window, cx),
            Page::Files => files::render(self, skin, metrics, window, cx),
            Page::Git => git::render(self, skin, metrics, window, cx),
            Page::Signal => signal::render(self, skin, metrics, window, cx),
        };
        // (over a theme's scene the pages are frosted as the chat is, its tint and fine edge; the switcher stands on the
        // scene, not on glass: P801, SidePanel.region 2026-12-03)
        let pane = skin
            .look
            .glass
            .filter(|_| skin.scened())
            .map(|glass| glass.pane);
        column()
            .w(px(panel_width))
            .h_full()
            .flex_shrink_0()
            .px(px(8.))
            .pb(px(8.))
            .gap(px(8.))
            .child(div().w_full().overflow_hidden().child(switcher))
            .child(
                column()
                    .flex_1()
                    .min_h_0()
                    .when_some(pane, |el, pane| {
                        el.rounded(px(4.))
                            .border_1()
                            .border_color(theme.border)
                            .bg(theme.list.opacity(pane))
                    })
                    .child(body),
            )
    }
}
