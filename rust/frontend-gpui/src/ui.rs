//! The small pieces every GPUI page is drawn with, Baude's and Record's alike: the sizes read from the theme's tokens
//! (Metrics), a column, a row, an icon, a flat button.

use gpui::{Div, Hsla, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, svg};
use gpui_kit::{Sizable, button::{Button, ButtonVariants}};

/// Sizes from schema/tokens, read once per frame from the theme.
#[derive(Clone, Copy)]
pub struct Metrics {
    pub body: f32,
    pub caption: f32,
    pub mono: f32,
    pub bar: f32,
    pub chat_max: f32,
    pub chat_tighten: f32,
    pub chat_h: f32,
    pub message: f32,
    /// The chat's padding above its first message and under its last (gap.chat-v).
    pub chat_v: f32,
    pub bubble: f32,
    pub card: f32,
    pub code: f32,
    pub composer: f32,
    /// A code block's height at most (replies' and tool outputs'): 2/3 of the chat's visible height, at least 160
    /// (CodeBlock.max_height, GTK's set_code_max_height); past it, it scrolls inside.
    pub code_max: f32,
}

impl Metrics {
    /// The chat's text at the zoom Ctrl/⌘ + − 0 set: its sizes in proportion (the sidebar's and header's left alone).
    pub fn zoomed(mut self, zoom: f32) -> Self {
        self.body *= zoom;
        self.caption *= zoom;
        self.mono *= zoom;
        self
    }

    /// Text Scale applies outside the transcript too. Chat zoom is
    /// applied separately, only to the chat and its associated documents.
    pub fn with_text_scale(self, settings: &client_core::state::Settings) -> Self {
        use client_core::prefs::{GeneralSettings, Scale};
        self.zoomed(settings.scale(Scale::Text) as f32)
    }

    pub fn of(theme: &baude_theme::Theme) -> Self {
        let n = |path, fallback| {
            theme
                .number(baude_theme::Mode::Light, path)
                .unwrap_or(fallback)
        };
        // (text at the size GTK's is on this desktop, every size in proportion: 12 on a Mac, not the tokens' 15)
        let body = n("font.body", 15.);
        let scale = crate::theme::text_scale(theme);
        Self {
            body: body * scale,
            caption: n("font.caption", 12.5) * scale,
            mono: body * scale * crate::fonts::code_scale(&crate::settings_ui::running_code_font()),
            // (a theme's skin.json header height (IceWM's slim title bar) over the tokens' Adwaita 46)
            bar: theme
                .artwork()
                .and_then(|artwork| artwork.skin.as_ref())
                .and_then(|skin| skin.properties.get("header")?.get("height")?.as_f64())
                .filter(|h| (28. ..=80.).contains(h))
                .map_or_else(|| n("gap.bar", 46.), |h| h as f32),
            chat_max: n("gap.chat-max", 860.),
            chat_tighten: n("gap.chat-tighten", 600.),
            chat_h: n("gap.chat-h", 16.),
            message: n("gap.message", 8.),
            chat_v: n("gap.chat-v", 12.),
            bubble: n("radius.bubble", 12.),
            card: n("radius.card", 8.),
            code: n("radius.code", 6.),
            composer: n("radius.composer", 12.),
            code_max: 600.,
        }
    }
}

pub fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}

pub fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}

pub fn icon(path: impl Into<gpui::SharedString>) -> gpui::Svg {
    svg().path(path).size(gpui_kit::icon_pixels(16.)).flex_shrink_0()
}

pub fn tinted(path: &'static str, color: Hsla) -> impl IntoElement {
    icon(path).text_color(color)
}

pub(crate) const BROWSER_BUTTON: f32 = 34.;

/// Browser navigation in the dock, detached window and Emission. Using a
/// child keeps the glyph independent of the theme's text size.
pub fn browser_button(id: &'static str, path: &'static str) -> Button {
    Button::new(id).ghost().size(px(BROWSER_BUTTON)).px_0()
        .child(gpui_kit::Icon::empty().path(path).size(px(18.)))
}

/// A flat 28 px square button over a page's bar (a resources view's, a code tab's): its icon in the theme's ink, its tip
/// what it does (none: no tip).
pub fn bar_button(id: impl Into<gpui::ElementId>, path: &'static str, tip: String, theme: &gpui_kit::Theme) -> gpui::Stateful<Div> {
    let shade = theme.foreground.opacity(0.08);
    div()
        .id(id)
        .size(px(28.))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |s| s.bg(shade))
        .when(!tip.is_empty(), |el| el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
        .child(svg().path(path).size(gpui_kit::icon_pixels(16.).min(px(24.))).text_color(theme.foreground))
}

/// A number for what's given, the same through a run of the program (element ids, a picture's file, whether something
/// changed).
pub fn hash(what: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    what.hash(&mut h);
    h.finish()
}

/// A right-click menu's item (press_menu's), doing act as it's pressed.
pub fn press_item<H: 'static>(
    id: &'static str,
    label: String,
    cx: &gpui::Context<H>,
    act: impl Fn(&mut H, &mut gpui::Window, &mut gpui::Context<H>) + 'static,
) -> gpui::Stateful<Div> {
    let shade = gpui_kit::ActiveTheme::theme(&**cx).foreground.opacity(0.08);
    div()
        .id(id)
        .px(px(10.))
        .py(px(5.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |s| s.bg(shade))
        .child(label)
        .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, window, cx| act(this, window, cx)))
}

/// A right-click menu at the pointer, over everything: its items (press_item) taken on the press, and shut (close) by a
/// press anywhere else.
pub fn press_menu<H: 'static>(
    at: gpui::Point<gpui::Pixels>,
    width: f32,
    close: fn(&mut H),
    items: Vec<gpui::Stateful<Div>>,
    cx: &gpui::Context<H>,
) -> gpui::AnyElement {
    let theme = gpui_kit::ActiveTheme::theme(&**cx);
    let menu = div()
        .min_w(px(width))
        .p(px(4.))
        .rounded(px(8.))
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .shadow_md()
        .occlude()
        .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
            close(this);
            cx.notify();
        }))
        .children(items);
    gpui::deferred(gpui::anchored().position(at).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(4).into_any_element()
}

/// A list at the box's caret (@'s names, /'s commands), its foot saying how many matched: over the words it's for.
pub fn caret_list(
    id: &'static str,
    width: f32,
    caret: gpui::Point<gpui::Pixels>,
    list: impl IntoElement,
    foot: String,
    dress: impl FnOnce(gpui::Stateful<Div>) -> gpui::Stateful<Div>,
    cx: &gpui::App,
) -> gpui::AnyElement {
    let theme = gpui_kit::ActiveTheme::theme(cx);
    let pop = column().id(id).w(px(width)).p(px(4.)).gap(px(4.)).rounded(px(10.)).bg(theme.popover).shadow_lg();
    let foot = div().w_full().flex().justify_end().text_size(px(12.)).text_color(theme.muted_foreground).child(foot);
    let at = gpui::point(caret.x - px(10.), caret.y - px(6.));
    gpui::deferred(
        gpui::anchored().position(at).anchor(gpui::Anchor::BottomLeft).snap_to_window_with_margin(px(8.)).child(dress(pop).child(list).child(foot)),
    )
    .with_priority(2)
    .into_any_element()
}

/// A compact 28 px header or sidebar button: an icon, a label, or both (pressed: the toggle's shade).
pub fn flat(id: impl Into<gpui::ElementId>) -> Button {
    Button::new(id).ghost().small()
}

// (rows' pieces every list draws: a row's status mark, a chat's darker inside: the side panel's lists, Signal's reader)
/// A row's status mark in its 16px slot: a spinner while it runs, ✓, grey ✕ (interrupted) or red ✕.
pub fn mark(mark: client_core::side_panel::rows::Mark, theme: &gpui_kit::Theme) -> gpui::AnyElement {
    let slot = div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    match mark {
        client_core::side_panel::rows::Mark::Running => slot
            .child(gpui_kit::spinner::Spinner::new().color(theme.muted_foreground))
            .into_any_element(),
        client_core::side_panel::rows::Mark::Done => slot
            .child(icon("adwaita/object-select-symbolic.svg").text_color(theme.success))
            .into_any_element(),
        client_core::side_panel::rows::Mark::Interrupted => slot
            .child(icon("adwaita/process-stop-symbolic.svg").text_color(theme.muted_foreground))
            .into_any_element(),
        client_core::side_panel::rows::Mark::Failed => slot
            .child(icon("adwaita/window-close-symbolic.svg").text_color(theme.danger))
            .into_any_element(),
    }
}

/// The darker inside (a chat's): where a subagent's or side question's thread is set, as the main chat is.
pub fn inside(skin: &crate::skin::Skin, theme: &gpui_kit::Theme) -> gpui::Div {
    let pane = skin.look.glass.filter(|_| skin.scened()).map(|g| g.pane);
    column()
        .rounded(px(4.))
        .border_1()
        .border_color(theme.border)
        .overflow_hidden()
        .bg(match pane {
            Some(pane) => theme.list.opacity(pane),
            None => theme.list,
        })
}
