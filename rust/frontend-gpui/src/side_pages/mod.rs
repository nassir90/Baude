//! A side panel as Baude's window has one at its right (sidepanel.SidePanel, schema/ui/SidePanel.region.json) and
//! Record's has (recordwindow's right_stack): a switcher over one page at a time, dressed by the theme's skin (a shelf
//! of presents, orbs), its pages on glass over a theme's scene; its place in the window (Frame: its width, its slide
//! open and shut, its rule dragged). The pages both windows show are here too, each a view of its own: Files and Git.
//! Baude's own pages are in its shell (shell/side_panel), drawn in this frame.

pub mod files;
pub mod git;
pub mod widgets;

use std::{rc::Rc, time::Instant};

use client_core::{
    side_panel::{self as core, slide::Slide, width},
    state::SettingsFile,
};
use gpui::{
    AnyElement, App, AppContext, Context, DragMoveEvent, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Task,
    Window, div, img, prelude::FluentBuilder, px, relative,
};
use gpui_kit::ActiveTheme;

use crate::{
    skin::{Skin, hsla},
    ui::{Metrics, column, icon, row},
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
    /// The width a drag of the rule gave it (settings panel_width): it opens at that. Record's is its first width,
    /// 340, unsaved (recordwindow's right bar, at its size request each start).
    pub remembered: Option<f32>,
    /// Sliding open or shut: the width drawn meanwhile.
    pub slide: Option<Slide>,
    /// The split it's the end of, as last drawn: the window less the left bar.
    pub split: f32,
    /// A drag of the rule: where it started (the pointer's x, the panel's width), and whether it's dragged shut.
    pub drag: Option<(f32, f32)>,
    pub held_shut: bool,
    /// Where a drag's width is saved (Baude's settings); None: not saved.
    pub settings: Option<Rc<SettingsFile>>,
    save: Option<Task<()>>,
    /// The bars that were shown before Maximise (sidebar, panel).
    pub maximised: Option<(bool, bool)>,
    /// The scenes' asks of the panel itself done (--scene panel:…).
    pub scene_done: bool,
    /// The switcher's sideways scroll, and the page it last brought into view.
    pub switcher: ScrollHandle,
    in_view: Option<(usize, i32)>,
}

/// A window with a side panel: its Frame, and whether the panel's open.
pub trait PanelHost: Sized + 'static {
    fn panel(&mut self) -> (&mut Frame, &mut bool);
}

/// A page's button in the switcher: its key (the element's id), its name, its icon's asset path.
#[derive(Clone)]
pub struct Tab {
    pub key: &'static str,
    pub title: String,
    pub icon: SharedString,
}

/// A page's icon as an asset path: its own where schema/icons has it, else its fallback (themed_icon).
pub fn icon_path(page: core::Page) -> SharedString {
    let (name, fallback) = page.icon();
    let path = |name: &str| format!("adwaita/{name}.svg");
    let pick = if crate::assets::icon(&path(name)).is_some() {
        name
    } else {
        fallback
    };
    path(pick).into()
}

/// A page's button: its key, name and icon.
pub fn tab(page: core::Page) -> Tab {
    Tab {
        key: page.key(),
        title: page.title(),
        icon: icon_path(page),
    }
}

/// Where a theme's scene is frosted behind the panel, panel_w wide at the right of a window w by h, under its bar
/// (bar high): its pages, under the switcher, which stands on the scene.
pub fn frost(w: f32, h: f32, bar: f32, panel_w: f32) -> baude_scene::Pane {
    let top = bar + 100.;
    baude_scene::Pane {
        rect: baude_scene::Rect {
            x: w - panel_w + 8.,
            y: top,
            width: panel_w - 16.,
            height: (h - top - 8.).max(1.),
        },
        radius: 0.,
    }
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

impl Frame {
    /// A panel that opens width wide (Record's right one: 340), its width not saved.
    pub fn opening_at(width: f32) -> Self {
        Self {
            remembered: Some(width),
            ..Default::default()
        }
    }

    /// The settings file read for the width a drag left the panel.
    pub fn open_settings(&mut self) {
        if let Ok(file) = SettingsFile::open_default() {
            self.remembered = file.current().panel_width.map(|w| w as f32);
            self.settings = Some(Rc::new(file));
        }
    }

    /// The most the panel can be: what leaves the chat its least (P115).
    pub fn most(&self) -> f32 {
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
    pub fn drawn(&self, open: bool, now: Instant) -> f32 {
        match self.slide {
            Some(slide) => slide.at(now) as f32,
            // (dragged shut and still held: shut till it's let go, not open again once its slide's done)
            None if self.held_shut => 0.,
            None if open => self.width.unwrap_or(PANEL_WIDTH),
            None => 0.,
        }
    }

    fn save_width(&self, w: f32) {
        if let Some(settings) = &self.settings
            && let Err(error) = settings.update(|s| s.panel_width = Some(f64::from(w.round())))
        {
            eprintln!("baude: the panel's width not saved: {error}");
        }
    }

    /// Placed for a frame in a split width wide (its slide's done, its width kept where the chat has its least as the
    /// window narrows): the width it's drawn at now and the width its pages are laid out at, or None while it's shut.
    pub fn lay_out(&mut self, open: bool, split: f32, window: &mut Window) -> Option<(f32, f32)> {
        let now = Instant::now();
        self.split = split;
        if self.slide.is_some_and(|slide| slide.done(now)) {
            self.slide = None;
        }
        if open {
            // (placed as it first shows; then kept where the chat has its least, as the window narrows)
            let (placed, most) = (self.placed(), self.most());
            let width = self.width.get_or_insert(placed);
            *width = width.min(most).max(width::LEAST as f32);
        }
        if self.slide.is_some() {
            window.request_animation_frame();
        } else if !open {
            return None;
        }
        let drawn = self.drawn(open, now);
        Some((drawn, self.width.unwrap_or(PANEL_WIDTH).max(drawn)))
    }

    /// The switcher scrolled so the page shown is in view as it's switched to or the panel's width changes: only as far
    /// as that takes, not at all if it's in view already (SidePanel.page_in_view, BaudeInternal#535).
    fn page_in_view(&mut self, shown: usize, panel_width: f32) {
        let key = (shown, panel_width.round() as i32);
        if self.in_view == Some(key) {
            return;
        }
        let handle = &self.switcher;
        let (Some(item), view) = (handle.bounds_for_item(shown), handle.bounds()) else {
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
        self.in_view = Some(key);
    }
}

/// The panel slid open (at the width it opens at) or shut (SideSlide.set_shown), from wherever it's got to.
pub fn set_open<T: PanelHost>(this: &mut T, show: bool, cx: &mut Context<T>) {
    let (frame, open) = this.panel();
    if show == *open {
        return;
    }
    let from = frame.drawn(*open, Instant::now());
    // (opened or shut by hand: a drag's hold let go of)
    frame.held_shut = false;
    frame.drag = None;
    *open = show;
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

/// The left bar's shortcuts are window-wide, including inside the editor.
/// macOS can mark physical function keys with the function modifier.
pub fn is_sidebar_key(event: &KeyDownEvent) -> bool {
    let key = &event.keystroke;
    let m = key.modifiers;
    !m.alt && !m.shift && !m.platform
        && ((key.key == "b" && m.control) || (key.key == "f9" && !m.control))
}

/// Ctrl+Alt+B (⌘+Alt+B): the panel's key, the window's before the focused box has it.
pub fn is_toggle_key(event: &KeyDownEvent) -> bool {
    let keys = &event.keystroke;
    let m = keys.modifiers;
    (m.control || m.platform) && m.alt && !m.shift && keys.key == "b"
}

/// The rule dragged (PaneSlide._drag_update): the panel follows, stopping at its least and the chat's; dragged on
/// till it'd be SHUT wide it slides shut, and out again it slides back.
fn rule_dragged<T: PanelHost>(this: &mut T, event: &DragMoveEvent<RuleDrag>, cx: &mut Context<T>) {
    let (frame, _) = this.panel();
    let Some((x, from)) = frame.drag else {
        return;
    };
    let want = from + (x - f32::from(event.event.position.x));
    let drawn = frame.drawn(true, Instant::now());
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
                save_width_soon(this, cx);
            }
        }
    }
    cx.notify();
}

/// The drag's over (PaneSlide._drag_end): shut as it ended, it's closed, to open at the width it was.
fn rule_dropped<T: PanelHost>(this: &mut T, cx: &mut Context<T>) {
    let (frame, open) = this.panel();
    let Some((_, from)) = frame.drag.take() else {
        return;
    };
    if frame.held_shut {
        frame.held_shut = false;
        frame.width = Some(from);
        frame.remembered = Some(from);
        *open = false;
        frame.save_width(from);
    }
    cx.notify();
}

fn save_width_soon<T: PanelHost>(this: &mut T, cx: &mut Context<T>) {
    if this.panel().0.settings.is_none() {
        return;
    }
    let task = cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(std::time::Duration::from_millis(width::SAVE_AFTER_MS))
            .await;
        let _ = this.update(cx, |this, _| {
            let (frame, _) = this.panel();
            if let Some(w) = frame.remembered {
                frame.save_width(w);
            }
        });
    });
    this.panel().0.save = Some(task);
}

/// The panel's column as the window lays it out, drawn width wide (its slide's frame asked for while it moves), its
/// pages (panel) inside, with its rule.
pub fn column_with_rule<T: PanelHost>(
    this: &mut T,
    drawn: f32,
    panel: impl IntoElement,
    cx: &mut Context<T>,
) -> AnyElement {
    // (a drag of its rule let go of where no drop came (outside the window): ended as a drop would end it)
    // (only one holding it shut: a press on the rule before its drag's begun isn't one to end)
    let (frame, _) = this.panel();
    if frame.held_shut && frame.drag.is_some() && !cx.has_active_drag() {
        rule_dropped(this, cx);
    }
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
                let (frame, _) = this.panel();
                if frame.slide.is_none() {
                    frame.drag = Some((
                        f32::from(event.position.x),
                        frame.width.unwrap_or(PANEL_WIDTH),
                    ));
                }
            }),
        )
        .on_drag(RuleDrag, |_, _, _, cx: &mut App| cx.new(|_| Nothing));
    div()
        .relative()
        .flex_shrink_0()
        .h_full()
        .w(px(drawn))
        .child(div().size_full().overflow_hidden().child(panel))
        .child(rule)
        .into_any_element()
}

/// The window's root, taking the rule's drag.
pub fn rule_listeners<T: PanelHost>(
    root: gpui::Stateful<gpui::Div>,
    cx: &mut Context<T>,
) -> gpui::Stateful<gpui::Div> {
    root.on_drag_move(cx.listener(|this, event: &DragMoveEvent<RuleDrag>, _, cx| {
        rule_dragged(this, event, cx)
    }))
    .on_drop(cx.listener(|this, _: &RuleDrag, _, cx| rule_dropped(this, cx)))
}

/// The pages' switcher at the panel's top (Adw.ViewSwitcher, narrow): a button each, its icon over its name, the one
/// shown shaded; under a skin a shelf of presents or orbs on a bar. Its pages in a row that scrolls sideways once the
/// panel's narrower than they are, the page shown kept in view: they never hold the panel wide (P748). pick: a page
/// clicked, by its place.
#[allow(clippy::too_many_arguments)]
pub fn switcher<T: PanelHost>(
    this: &mut T,
    tabs: &[Tab],
    shown: usize,
    panel_width: f32,
    skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<T>,
    pick: impl Fn(&mut T, usize, &mut Context<T>) + Clone + 'static,
) -> AnyElement {
    let theme = cx.theme().clone();
    let kind = skin.switcher();
    let (frame, _) = this.panel();
    frame.page_in_view(shown, panel_width);
    let mut bar = row()
        .id("switcher")
        .w_full()
        .justify_between()
        .overflow_x_scroll()
        .track_scroll(&frame.switcher)
        .px(px(6.))
        .pt(px(2.))
        .pb(px(4.));
    for (index, tab) in tabs.iter().enumerate() {
        let active = shown == index;
        let name = tab.title.clone();
        let path = tab.icon.clone();
        let words = || {
            column().items_center().line_height(relative(1.1)).children(
                name.split_whitespace()
                    .map(|word| div().whitespace_nowrap().child(word.to_owned())),
            )
        };
        // (one line, cut short to an ellipsis when the button's too narrow for it: the narrow policy's titles; the
        // buttons share the row)
        let share = ((panel_width - 28.) / tabs.len().max(1) as f32).max(32.);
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
                            .text_color(hsla(tag.tag_ink).opacity(if active { 1. } else { 0.75 }))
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
        let pick = pick.clone();
        bar = bar.child(
            div()
                .id(tab.key)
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
                    pick(this, index, cx);
                    cx.notify();
                })),
        );
    }
    match kind {
        Some("shelf") => skin
            .shelf(div().w_full().child(bar.pb(px(5.))))
            .into_any_element(),
        Some("orbs") => {
            let blob = skin.look.blob.as_ref().map(|b| b.bar).unwrap();
            div()
                .mx(px(4.))
                .rounded(px(26.))
                .py(px(4.))
                .bg(gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(hsla(blob[0]), 0.),
                    gpui::linear_color_stop(hsla(blob[1]), 1.),
                ))
                .child(bar)
                .into_any_element()
        }
        _ => bar.into_any_element(),
    }
}

/// The side panel already insets the page at both sides and its foot.
pub const PANEL_INSET: f32 = 8.;

/// The panel itself, panel_width wide: its switcher at the top, the page shown under it. Over a theme's scene the
/// pages are frosted as the chat is, its tint and fine edge; the switcher stands on the scene, not on glass (P801,
/// SidePanel.region 2026-12-03).
pub fn panel(
    panel_width: f32,
    switcher: AnyElement,
    body: impl IntoElement,
    skin: &Skin,
    cx: &App,
) -> gpui::Div {
    let theme = cx.theme();
    let pane = skin
        .look
        .glass
        .filter(|_| skin.scened())
        .map(|glass| glass.pane);
    column()
        .w(px(panel_width))
        .h_full()
        .flex_shrink_0()
        .px(px(PANEL_INSET))
        .pb(px(PANEL_INSET))
        .gap(px(PANEL_INSET))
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
