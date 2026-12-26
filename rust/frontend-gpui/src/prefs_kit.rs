//! The pieces Settings and the app's dialogs are drawn from in GPUI, as libadwaita draws them:
//! a dialog over the window (its header, its page switcher), a page of groups, a group's boxed rows, a row (title,
//! subtitle, prefixes, suffixes), switch, drop-down and spin rows, dim and caption labels, a toast. Colours are the
//! theme's (gpui-component's, as baude-theme maps a package's palette). Baude's and Record's Settings both (Record's
//! drawn as Baude's: owner, 2026-12-16).

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, InteractiveElement, ParentElement, Window,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
    svg,
};
use gpui_kit::{in_sight::stop, press::PicksOnRelease as _};
use gpui_kit::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
};

use crate::{steps::mark, words::words};

pub const DIALOG_RADIUS: f32 = 14.;
/// The window left seen round a dialog.
pub const DIALOG_ROUND: f32 = 24.;
pub const CARD_RADIUS: f32 = 12.;
pub const ROW_MIN_H: f32 = 50.;

/// The colours a dialog's parts take.
#[derive(Clone, Copy)]
pub struct Look {
    pub dialog: Hsla,
    pub card: Hsla,
    pub border: Hsla,
    pub fg: Hsla,
    pub dim: Hsla,
    pub accent: Hsla,
    pub accent_fg: Hsla,
    pub shade: Hsla,
    pub warning: Hsla,
    /// Keyboard focus's ring.
    pub ring: Hsla,
    pub dark: bool,
}

impl Look {
    pub fn of(cx: &App) -> Self {
        let t = cx.theme();
        let dark = t.mode.is_dark();
        Self {
            dialog: t.background,
            // (the theme's card colour: a package's own, or white and dark grey in the Default theme)
            card: t.popover,
            border: t.border,
            fg: t.foreground,
            dim: t.muted_foreground,
            accent: t.primary,
            accent_fg: t.primary_foreground,
            shade: if dark {
                gpui::black().opacity(0.45)
            } else {
                gpui::black().opacity(0.3)
            },
            warning: t.warning,
            ring: t.ring,
            dark,
        }
    }
}

pub fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

pub fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}

/// An icon by its asset path (adwaita/…, baude/…, models/…, apps/…), in the text colour.
pub fn icon(path: impl Into<SharedString>, size: f32) -> gpui::Svg {
    svg().path(path).size(gpui_kit::icon_pixels(size)).flex_shrink_0()
}

/// An icon theme name as the asset it's drawn from: baude-app-… and baude-model-… in theirs, the rest Adwaita's.
pub fn icon_path(name: &str) -> SharedString {
    if name.starts_with("baude-model-") {
        format!("models/{name}.svg").into()
    } else if name.starts_with("baude-kube-") {
        format!("kube/{name}.svg").into()
    } else if name.starts_with("baude-") {
        format!("baude/{name}.svg").into()
    } else {
        format!("adwaita/{name}.svg").into()
    }
}

pub fn dim(text: impl Into<SharedString>, look: Look) -> Div {
    div().text_color(look.dim).child(text.into())
}

pub fn heading(text: impl Into<SharedString>) -> Div {
    div().font_weight(FontWeight::BOLD).child(text.into())
}

/// A group's title over its boxed rows, a rule between each (Adw.PreferencesGroup + boxed-list).
pub fn group(
    title: Option<SharedString>,
    suffix: Option<AnyElement>,
    rows: Vec<AnyElement>,
    look: Look,
) -> Div {
    let mut out = column().gap(px(12.)).w_full();
    if title.is_some() || suffix.is_some() {
        out = out.child(
            row()
                .w_full()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::BOLD)
                        .children(title),
                )
                .children(suffix),
        );
    }
    if rows.is_empty() {
        return out;
    }
    out.child(boxed(rows, look))
}

/// Rows in a rounded card, a rule between each.
pub fn boxed(rows: Vec<AnyElement>, look: Look) -> Div {
    let n = rows.len();
    let mut card = column()
        .w_full()
        .rounded(px(CARD_RADIUS))
        .bg(look.card)
        .border_1()
        .border_color(look.border.opacity(if look.dark { 0.5 } else { 0.7 }))
        .overflow_hidden();
    for (i, r) in rows.into_iter().enumerate() {
        card = card.child(r);
        if i + 1 < n {
            card = card.child(div().h(px(1.)).w_full().bg(look.border.opacity(0.6)));
        }
    }
    card
}

/// A row: prefixes, its title (and subtitle under it), then suffixes at its end.
pub fn action_row(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    prefix: Vec<AnyElement>,
    suffix: Vec<AnyElement>,
    look: Look,
) -> Div {
    let subtitle = subtitle.map(|s| div().text_size(px(13.)).text_color(look.dim).child(s)).map(gpui::IntoElement::into_any_element);
    action_row_el(title, subtitle, prefix, suffix, look)
}

/// An action row whose subtitle is an element of its own (selectable text, say).
pub fn action_row_el(
    title: impl Into<SharedString>,
    subtitle: Option<AnyElement>,
    prefix: Vec<AnyElement>,
    suffix: Vec<AnyElement>,
    look: Look,
) -> Div {
    let _ = look;
    let title: SharedString = title.into();
    row()
        .w_full()
        .min_h(px(ROW_MIN_H))
        .px(px(12.))
        .py(px(8.))
        .gap(px(12.))
        .children(prefix)
        .child(
            column()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                // (a long title wraps, as a libadwaita row's does)
                .when(!title.is_empty(), |c| {
                    c.child(div().whitespace_normal().child(title))
                })
                .children(subtitle),
        )
        .children(suffix)
}

/// A row pressed whole (Send Feedback, a group's): a stop of Tab's.
pub fn row_button(row: Div, id: impl Into<ElementId>, look: Look) -> Stateful<Div> {
    stop(row.id(id).cursor_pointer().rounded(px(CARD_RADIUS)), look.ring)
}

/// A row greyed (insensitive): drawn at half strength.
pub fn greyed(el: Div, on: bool) -> Div {
    el.when(on, |e| e.opacity(0.5))
}

/// A switch, as libadwaita draws one.
pub fn switch(id: impl Into<ElementId>, on: bool, look: Look) -> Stateful<Div> {
    let id = id.into();
    let mark = mark(&id, if on { "on" } else { "off" });
    // (white, but on an accent all but white, as Claude's dark theme has it: in what's read on that)
    let knob = div()
        .size(px(20.))
        .rounded_full()
        .bg(if on && look.accent.l > 0.85 { look.accent_fg } else { gpui::white() })
        .shadow_sm();
    let track = div()
        .id(id)
        .flex_shrink_0()
        .w(px(48.))
        .h(px(26.))
        .rounded_full()
        .p(px(3.))
        .bg(if on {
            look.accent
        } else {
            look.fg.opacity(0.15)
        })
        .flex()
        .flex_row()
        .when(on, |d| d.justify_end())
        .child(knob)
        .children(mark)
        .cursor_pointer();
    stop(track, look.fg)
}

/// A drop-down's face: its value, an arrow (a ComboRow's suffix).
pub fn drop_face(
    id: impl Into<ElementId>,
    value: impl Into<SharedString>,
    prefix: Option<AnyElement>,
    look: Look,
) -> Stateful<Div> {
    drop_face_arrow(id, value, prefix, true, look)
}

/// A drop-down's face, its arrow only where there's a choice to make (one entry, or greyed: none, as libadwaita).
pub fn drop_face_arrow(
    id: impl Into<ElementId>,
    value: impl Into<SharedString>,
    prefix: Option<AnyElement>,
    arrow: bool,
    look: Look,
) -> Stateful<Div> {
    let (id, value) = (id.into(), value.into());
    let mark = mark(&id, value.clone());
    let face = row()
        .id(id)
        .gap(px(6.))
        .px(px(8.))
        .py(px(4.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(look.fg.opacity(0.06)))
        .children(prefix)
        .child(value)
        .children(mark)
        .when(arrow, |r| {
            r.child(icon("adwaita/pan-down-symbolic.svg", 14.).text_color(look.fg))
        });
    // (nothing to choose, nothing to stop at)
    stop(face, look.ring).tab_stop(arrow)
}

/// A drop-down's list (open under its face): each option, the picked one ticked; scrolled where it's a long one.
pub fn drop_list(id: impl Into<ElementId>, options: Vec<AnyElement>, look: Look, width: f32) -> Stateful<Div> {
    drop_panel(options, look, width).id(id).max_h(px(360.)).overflow_y_scroll()
}

/// What a drop-down opens, with something in it that scrolls by itself. What it's over has none of the presses on it
/// (#720: a font picked over another row's drop-down opened that one).
pub fn drop_panel(content: Vec<AnyElement>, look: Look, width: f32) -> Div {
    column()
        .w(px(width))
        .p(px(6.))
        .gap(px(2.))
        .rounded(px(10.))
        .bg(look.card)
        .shadow_lg()
        .picks_on_release()
        .children(content)
}

/// One option of a drop-down or menu: its prefix, label, and a tick where picked.
pub fn option_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    prefix: Option<AnyElement>,
    picked: bool,
    look: Look,
) -> Stateful<Div> {
    option_row_noted(id, label, None, prefix, picked, look)
}

/// An option with what it means under its label.
pub fn option_row_noted(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    note: Option<String>,
    prefix: Option<AnyElement>,
    picked: bool,
    look: Look,
) -> Stateful<Div> {
    let (id, label) = (id.into(), label.into());
    let mark = mark(&id, label.clone());
    row()
        .id(id)
        .gap(px(8.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(look.fg.opacity(0.08)))
        .children(prefix)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(label)
                .children(note.map(|n| div().text_size(px(12.)).text_color(look.dim).whitespace_normal().child(n))),
        )
        .child(
            icon("adwaita/object-select-symbolic.svg", 16.)
                .text_color(look.fg)
                .when(!picked, |i| i.opacity(0.)),
        )
        .children(mark)
}

/// A spin row's buttons around its value (Adw.SpinRow): − value +.
pub fn spin(id: &str, value: f64, look: Look) -> (Div, ElementId, ElementId) {
    let down: ElementId = SharedString::from(format!("{id}-down")).into();
    let up: ElementId = SharedString::from(format!("{id}-up")).into();
    let face = row().gap(px(6.)).child(
        div()
            .min_w(px(36.))
            .text_color(look.fg)
            .child(format!("{value:.1}")),
    );
    (face, down, up)
}

/// A small flat button showing an icon (never a character in its place, drawn by whichever font has it), its tip what
/// it does.
pub fn icon_button(id: impl Into<ElementId>, icon: &str, tip: String) -> Button {
    Button::new(id).icon(gpui_kit::Icon::empty().path(SharedString::from(icon.to_owned()))).small().ghost().tooltip(tip)
}

/// A button with words, marked for a run that's used as it goes.
fn worded(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    let (id, label) = (id.into(), label.into());
    let mark = mark(&id, label.clone());
    Button::new(id).label(label).children(mark)
}

/// A dialog's own close, at its header's end.
pub fn close_button(id: impl Into<ElementId>) -> Button {
    icon_button(id, "adwaita/window-close-symbolic.svg", client_core::copy::say("common.close", &[]))
}

/// A dialog's own button (its header's Cancel and Save, a form's answer, an action bar's): Adwaita's 34 tall, 12
/// either side of its words, as kit::response's; text_button and suggested are the small ones a row holds.
pub fn dialog_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    worded(id, label)
}

/// A dialog's own main button (dialog_button's size), in the accent.
pub fn dialog_suggested(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    worded(id, label).primary()
}

/// A small button a row holds (Restart beside a setting, a toast's).
pub fn text_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    worded(id, label).small()
}

/// A small button a row holds, in the accent.
pub fn suggested(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    worded(id, label).small().primary()
}

/// A page switcher across a dialog's header (Adw.ViewSwitcher, wide): each page its icon and name side by side,
/// the shown one shaded.
pub fn switcher_button(
    id: impl Into<ElementId>,
    icon_path: SharedString,
    label: impl Into<SharedString>,
    on: bool,
    look: Look,
) -> Stateful<Div> {
    let tab = row()
        .id(id)
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .when(on, |d| d.bg(look.fg.opacity(0.1)))
        .hover(|s| s.bg(look.fg.opacity(0.07)))
        .child(icon(icon_path, 16.).text_color(look.fg))
        .child(div().font_weight(FontWeight::BOLD).child(label.into()));
    stop(tab, look.ring)
}

/// The same switcher along a narrow dialog's foot (Adw.ViewSwitcherBar): each page its icon over its name.
pub fn foot_switcher_button(
    id: impl Into<ElementId>,
    icon_path: SharedString,
    label: impl Into<SharedString>,
    on: bool,
    look: Look,
) -> Stateful<Div> {
    let tab = column()
        .id(id)
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(3.))
        .px(px(2.))
        .py(px(5.))
        .rounded(px(6.))
        .cursor_pointer()
        .when(on, |d| d.bg(look.fg.opacity(0.1)))
        .hover(|s| s.bg(look.fg.opacity(0.07)))
        .child(icon(icon_path, 16.).text_color(look.fg))
        .child(div().max_w_full().truncate().text_size(px(11.)).font_weight(FontWeight::BOLD).child(label.into()));
    stop(tab, look.ring)
}

/// How wide words are at a size and weight.
pub fn text_width(said: &str, size: f32, weight: FontWeight, window: &Window) -> f32 {
    let mut run = window.text_style().to_run(said.len());
    run.font.weight = weight;
    f32::from(window.text_system().layout_line(said, px(size), &[run], None).width)
}

/// How wide a dialog that's wide at most is in this window.
pub fn dialog_width(wide: f32, window: &Window) -> f32 {
    (f32::from(window.viewport_size().width) - 2. * DIALOG_ROUND).min(wide)
}

/// A dialog over the window: the window shaded under it, the dialog centred, rounded, its header then its body.
pub fn dialog(
    id: impl Into<ElementId>,
    width: f32,
    height: Option<f32>,
    header: Div,
    body: AnyElement,
    look: Look,
) -> Div {
    let card = column()
        .id(id)
        .w(px(width))
        .max_w_full()
        .when_some(height, |c, h| c.h(px(h)))
        .when(height.is_none(), |c| c.max_h_full())
        .max_h_full()
        .rounded(px(DIALOG_RADIUS))
        .bg(look.dialog)
        .border_1()
        .border_color(look.border)
        .shadow_lg()
        .overflow_hidden()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(header)
        .child(column().flex_1().min_h_0().child(body));
    div()
        .absolute()
        .inset_0()
        .bg(look.shade)
        .flex()
        .items_center()
        .justify_center()
        .p(px(DIALOG_ROUND))
        .child(card)
}

/// A dialog's header: what's at its start, its title (or switcher) centred, what's at its end.
pub fn header(start: Vec<AnyElement>, title: AnyElement, end: Vec<AnyElement>) -> Div {
    row()
        .w_full()
        .h(px(47.))
        .px(px(6.))
        .gap(px(6.))
        .flex_shrink_0()
        .child(row().flex_1().gap(px(6.)).children(start))
        .child(div().flex_shrink_0().child(title))
        .child(row().flex_1().justify_end().gap(px(6.)).children(end))
}

/// A title, and a subtitle under it (Adw.WindowTitle).
pub fn window_title(
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    look: Look,
) -> Div {
    column()
        .items_center()
        .child(div().font_weight(FontWeight::BOLD).child(title.into()))
        .children(
            subtitle
                .filter(|s| !s.is_empty())
                .map(|s| div().text_size(px(12.)).text_color(look.dim).child(s)),
        )
}

/// An alert dialog (Adw.AlertDialog): heading, body, what's under them, its responses side by side at the foot.
pub fn alert(
    id: impl Into<ElementId>,
    heading: impl Into<SharedString>,
    body: Option<SharedString>,
    extra: Option<AnyElement>,
    responses: Vec<AnyElement>,
    width: f32,
    look: Look,
) -> Div {
    let content = column()
        .p(px(24.))
        .gap(px(12.))
        .items_center()
        .child(
            div()
                .text_size(px(20.))
                .font_weight(FontWeight::BOLD)
                .w_full()
                .text_center()
                .child(words("alert-heading", heading)),
        )
        .children(body.map(|b| div().w_full().text_center().text_color(look.fg).child(words("alert-body", b))))
        .children(extra.map(|e| column().w_full().child(e)));
    let foot = row()
        .w_full()
        .gap(px(12.))
        .px(px(24.))
        .pb(px(24.))
        .children(responses);
    let card = column()
        .id(id)
        .w(px(width))
        .max_w_full()
        .max_h_full()
        .rounded(px(DIALOG_RADIUS))
        .bg(look.dialog)
        .border_1()
        .border_color(look.border)
        .shadow_lg()
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            column()
                .id("alert-scroll")
                .overflow_y_scroll()
                .flex_1()
                .min_h_0()
                .child(content),
        )
        .child(foot);
    div()
        .absolute()
        .inset_0()
        .bg(look.shade)
        .flex()
        .items_center()
        .justify_center()
        .p(px(DIALOG_ROUND))
        .child(card)
}

/// Whether what has a window's focus is still drawn there. Left on what's gone, gpui sends keys to its root view alone,
/// past every listener of the window's.
#[derive(Default)]
pub struct DrawnFocus {
    /// What had the focus, not drawn, at the last draw.
    unseen: Option<Option<gpui::FocusHandle>>,
}

impl DrawnFocus {
    /// Asked once a draw: nothing under root (the window's own, tracked) has the focus. Read against the frame last
    /// drawn, which hasn't something focused just now (a field, a menu) in it yet: so only if it's still not drawn a
    /// draw later.
    pub fn lost(&mut self, root: &gpui::FocusHandle, window: &mut Window, cx: &mut App) -> bool {
        let focused = window.focused(cx);
        let lost = focused.is_none() || !root.contains_focused(window, cx);
        let was = std::mem::replace(&mut self.unseen, lost.then(|| focused.clone()));
        if !lost {
            // (what has it may go in this very draw, a menu's search as it closes: looked at again once that's done)
            let root = root.clone();
            window.defer(cx, move |window, cx| {
                if !root.contains_focused(window, cx) {
                    window.refresh();
                }
            });
            return false;
        }
        if was.as_ref() != Some(&focused) {
            // (asked for as it's drawn, a refresh is nothing: once it's done)
            window.defer(cx, |window, _| window.refresh());
            return false;
        }
        self.unseen = None;
        true
    }
}

/// Who has the keys while dialogs are open over a window (Settings, an alert, one opened over another): what's typed goes
/// to the one on top, never to what's under it, which has them back as it closes.
#[derive(Default)]
pub struct DialogKeys {
    /// What had them before each dialog open now, the lowest first; none where nothing did but the window itself.
    had: Vec<Option<gpui::FocusHandle>>,
    /// What had them at the last draw.
    last: Option<gpui::FocusHandle>,
    /// What has them as a dialog closes, not drawn: just given them, or gone.
    unseen: Option<gpui::FocusHandle>,
}

impl DialogKeys {
    /// Asked once a draw, open how many dialogs are, the one on top drawn in dialog's focus and all of it under root's
    /// (the window's); not while a menu's open over them. Whether the last has closed with the keys nobody's, what had
    /// them gone too: they're the caller's to put somewhere.
    pub fn keep(&mut self, open: usize, root: &gpui::FocusHandle, dialog: &gpui::FocusHandle, window: &mut Window, cx: &mut App) -> bool {
        // (all of these are read against the frame last drawn)
        let focused = window.focused(cx);
        let drawn = |at: &gpui::FocusHandle, window: &Window| root.contains(at, window);
        let seen = focused.clone().filter(|at| drawn(at, window));
        if open > self.had.len() {
            // (a field of the dialog's own, focused as it opened, isn't in that frame yet: it keeps them)
            if seen.is_some() || focused.is_none() {
                window.focus(dialog, cx);
            }
            self.had.resize(open, seen.or(self.last.take()).filter(|at| at != root));
            return false;
        }
        if open < self.had.len() {
            if let Some(at) = focused.filter(|at| at != root && !dialog.contains(at, window)) {
                // (isn't drawn: looked at again in the next frame, which has it if it was given them just now)
                if seen.is_none() && self.unseen.as_ref() != Some(&at) {
                    self.unseen = Some(at);
                    window.defer(cx, |window, _| window.refresh());
                    return false;
                }
                // (something else was given them as it closed)
                if seen.is_some() {
                    self.unseen = None;
                    self.had.truncate(open);
                    return false;
                }
            }
            self.unseen = None;
            let had = self.had.swap_remove(open).filter(|had| drawn(had, window));
            self.had.truncate(open);
            let nobody = had.is_none() && open == 0;
            if let Some(to) = had.or((open > 0).then(|| dialog.clone())) {
                window.focus(&to, cx);
            }
            return nobody;
        }
        // (a dialog's, or not what's under it as far as can be seen yet)
        self.last = focused.filter(|at| open == 0 || dialog.contains(at, window) || !drawn(at, window));
        if open > 0 && self.last.is_none() {
            window.focus(dialog, cx);
        }
        false
    }

    /// How many dialogs were open at the last draw.
    pub fn open(&self) -> usize {
        self.had.len()
    }

    /// What had the keys before any of the dialogs open now.
    pub fn under(&self) -> Option<&gpui::FocusHandle> {
        self.had.first()?.as_ref()
    }
}

/// The next of a drop-down's count for ↑ or ↓ with its face focused, at the one it's on (none: another key, or at its
/// end).
pub fn arrows(key: &str, at: usize, count: usize) -> Option<usize> {
    match key {
        "down" => Some(at + 1).filter(|at| *at < count),
        "up" => at.checked_sub(1),
        _ => None,
    }
}

/// Tab (forward) or Shift+Tab with a dialog open, all of it inside dialog's focus: the next of its own stops in its tab
/// order, round from the last to the first (libadwaita's dialogs).
pub fn tab_in_dialog(dialog: &gpui::FocusHandle, forward: bool, window: &mut Window, cx: &mut App) {
    // (the window's stops walked till one inside the dialog: its own come in its tab_index order)
    for _ in 0..512 {
        if forward {
            window.focus_next(cx);
        } else {
            window.focus_prev(cx);
        }
        if dialog.contains_focused(window, cx) && !dialog.is_focused(window) {
            window.refresh();
            return;
        }
    }
    window.focus(dialog, cx);
}

/// A response button stretched to share the alert's foot.
pub fn response(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: Response,
) -> Button {
    let b = worded(id, label);
    let b = match kind {
        // (libadwaita's plain response: a grey pill, not a white one)
        Response::Plain => b.bg(gpui::hsla(0., 0., 0.5, 0.16)),
        Response::Suggested => b.primary(),
        // (libadwaita's destructive response: red words on a pale red pill)
        Response::Destructive => b
            .bg(gpui::hsla(0.99, 0.75, 0.55, 0.18))
            .text_color(gpui::hsla(0.99, 0.75, 0.45, 1.)),
    };
    b.flex_1()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Response {
    Plain,
    Suggested,
    Destructive,
}

/// A toast at the window's foot: its words, a button where it has one, and its ✕ (toast_close). Long words
/// wrap, the rest beside them still shown; a press on it is its own, not what's under it.
pub fn toast(text: impl Into<SharedString>, button: Option<AnyElement>, close: Button) -> Div {
    row()
        .occlude()
        .max_w(px(640.))
        .mx(px(16.))
        .gap(px(12.))
        .pl(px(16.))
        .pr(px(8.))
        .py(px(8.))
        .rounded(px(22.))
        .bg(gpui::rgb(0x353535))
        .text_color(gpui::white())
        .shadow_lg()
        .child(div().min_w_0().child(text.into()))
        .children(button)
        .child(close)
}

/// A toast's close, white on it in light and dark.
pub fn toast_close(id: impl Into<ElementId>) -> Button {
    close_button(id).text_color(gpui::white())
}

/// A host's name in a faint rounded box.
pub fn host_tag(name: impl Into<SharedString>, look: Look) -> Div {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(6.))
        .bg(look.fg.opacity(0.08))
        .text_size(px(12.))
        .font_family("monospace")
        .child(name.into())
}

/// A limit's bar (the context bar): filled that far in the accent, its percentage at its start.
pub fn meter(fraction: f64, text: impl Into<SharedString>, look: Look) -> Div {
    let text: SharedString = text.into();
    let frac = fraction.clamp(0.0, 1.0) as f32;
    div()
        .relative()
        .h(px(16.))
        .w_full()
        .min_w(px(60.))
        .rounded(px(5.))
        .bg(look.fg.opacity(0.1))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(gpui::relative(frac))
                .bg(look.accent)
                .rounded(px(5.)),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .pl(px(5.))
                .text_size(px(10.5))
                .text_color(if frac > 0.12 { look.accent_fg } else { look.fg })
                .child(text),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, FocusHandle, IntoElement, Render, TestAppContext};

    /// A window with a menu's search open over it, which goes with nothing else redrawn.
    struct Holder {
        root: FocusHandle,
        search: Option<FocusHandle>,
        drawn: DrawnFocus,
    }

    impl Render for Holder {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            if self.drawn.lost(&self.root, window, cx) {
                window.focus(&self.root, cx);
            }
            div().size_full().track_focus(&self.root).children(self.search.as_ref().map(|s| div().track_focus(s)))
        }
    }

    /// Given a menu's search with the keys, when the menu closes and nothing more happens, then the window has them again.
    #[gpui::test]
    fn what_closes_with_the_keys_gives_them_back(cx: &mut TestAppContext) {
        let (holder, cx) = cx.add_window_view(|window, cx| {
            let search = cx.focus_handle();
            window.focus(&search, cx);
            Holder { root: cx.focus_handle(), search: Some(search), drawn: DrawnFocus::default() }
        });
        cx.run_until_parked();
        let (root, search) = holder.read_with(cx, |h, _| (h.root.clone(), h.search.clone().unwrap()));
        assert!(cx.update(|window, _| search.is_focused(window)));
        holder.update(cx, |h, cx| {
            h.search = None;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.update(|window, _| root.is_focused(window)));
    }

    /// A window with a chat's box in it and dialogs open over it, each with a button and, one with a search, that too.
    struct Dialogs {
        root: FocusHandle,
        chat: FocusHandle,
        dialog: FocusHandle,
        keys: DialogKeys,
        over: Vec<(FocusHandle, Option<FocusHandle>)>,
        left: bool,
        /// Whether the keys are asked after: not while a menu or another kind of dialog is open over them.
        asked: bool,
        /// Another box shown beside the chat's.
        beside: Option<FocusHandle>,
    }

    impl Render for Dialogs {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.left |= self.asked && self.keys.keep(self.over.len(), &self.root, &self.dialog, window, cx);
            let top = self.over.len();
            div().size_full().track_focus(&self.root).child(div().track_focus(&self.chat)).children(self.beside.as_ref().map(|b| div().track_focus(b))).children(self.over.iter().enumerate().map(|(i, (button, search))| {
                gpui::prelude::FluentBuilder::when(div(), i + 1 == top, |d| d.track_focus(&self.dialog))
                    .child(div().track_focus(button))
                    .children(search.as_ref().map(|s| div().track_focus(s)))
            }))
        }
    }

    /// A window as above with the chat's box having the keys, and what the test opens, closes and asks in it.
    fn dialogs(cx: &mut TestAppContext) -> (gpui::Entity<Dialogs>, &mut gpui::VisualTestContext) {
        let (it, cx) = cx.add_window_view(|window, cx| {
            let chat = cx.focus_handle();
            window.focus(&chat, cx);
            Dialogs { root: cx.focus_handle(), chat, dialog: cx.focus_handle(), keys: DialogKeys::default(), over: Vec::new(), left: false, asked: true, beside: None }
        });
        cx.run_until_parked();
        (it, cx)
    }

    /// One more dialog opened over the window, its search with the keys if it has one; its button and that search.
    fn opened(it: &gpui::Entity<Dialogs>, search: bool, cx: &mut gpui::VisualTestContext) -> (FocusHandle, Option<FocusHandle>) {
        let made = it.update_in(cx, |d, window, cx| {
            let made = (cx.focus_handle(), search.then(|| cx.focus_handle()));
            if let Some(search) = &made.1 {
                window.focus(search, cx);
            }
            d.over.push(made.clone());
            cx.notify();
            made
        });
        cx.run_until_parked();
        made
    }

    fn closed(it: &gpui::Entity<Dialogs>, cx: &mut gpui::VisualTestContext) {
        it.update(cx, |d, cx| {
            d.over.pop();
            cx.notify();
        });
        cx.run_until_parked();
    }

    /// Given a chat's box with the keys, when dialogs open over it and each other, then each has them in turn, and gives
    /// them back as it closes.
    #[gpui::test]
    fn each_dialog_has_the_keys_and_gives_them_back(cx: &mut TestAppContext) {
        let (it, cx) = dialogs(cx);
        let (chat, dialog) = it.read_with(cx, |d, _| (d.chat.clone(), d.dialog.clone()));
        let (button, _) = opened(&it, false, cx);
        assert!(cx.update(|window, _| dialog.is_focused(window)));
        assert_eq!(it.read_with(cx, |d, _| d.keys.under().cloned()), Some(chat.clone()));
        cx.update(|window, cx| window.focus(&button, cx));
        cx.run_until_parked();
        assert!(cx.update(|window, _| button.is_focused(window)));
        opened(&it, false, cx);
        assert!(cx.update(|window, _| dialog.is_focused(window)));
        // (what's under it asking for them is refused)
        for under in [&chat, &button] {
            it.update_in(cx, |_, window, cx| {
                window.focus(under, cx);
                cx.notify();
            });
            cx.run_until_parked();
            assert!(cx.update(|window, _| dialog.is_focused(window)));
        }
        closed(&it, cx);
        assert!(cx.update(|window, _| button.is_focused(window)));
        closed(&it, cx);
        assert!(cx.update(|window, _| chat.is_focused(window)));
        assert!(!it.read_with(cx, |d, _| d.left));
    }

    /// Given a dialog that opens with its own search focused, when it's open the search keeps the keys, and when it closes
    /// what had them before has them back.
    #[gpui::test]
    fn a_dialogs_own_search_keeps_the_keys(cx: &mut TestAppContext) {
        let (it, cx) = dialogs(cx);
        let chat = it.read_with(cx, |d, _| d.chat.clone());
        let search = opened(&it, true, cx).1.unwrap();
        assert!(cx.update(|window, _| search.is_focused(window)));
        closed(&it, cx);
        assert!(cx.update(|window, _| chat.is_focused(window)));
        assert!(!it.read_with(cx, |d, _| d.left));
    }

    /// Given a dialog opened with only the window itself having the keys, when it closes, then the caller is told they're
    /// nobody's.
    #[gpui::test]
    fn with_nothing_to_go_back_to_the_window_is_told(cx: &mut TestAppContext) {
        let (it, cx) = dialogs(cx);
        it.update_in(cx, |d, window, cx| window.focus(&d.root, cx));
        cx.run_until_parked();
        opened(&it, false, cx);
        closed(&it, cx);
        assert!(it.read_with(cx, |d, _| d.left));
    }

    /// Given a dialog open, when it closes with the keys on something of its own that's gone from the window before it's
    /// asked (another kind of dialog, opened from it, gave them back there), then what had them first has them.
    #[gpui::test]
    fn keys_left_on_what_is_gone_go_back(cx: &mut TestAppContext) {
        let (it, cx) = dialogs(cx);
        let chat = it.read_with(cx, |d, _| d.chat.clone());
        let (button, _) = opened(&it, false, cx);
        it.update(cx, |d, cx| {
            d.over.pop();
            d.asked = false;
            cx.notify();
        });
        cx.run_until_parked();
        it.update_in(cx, |d, window, cx| {
            window.focus(&button, cx);
            d.asked = true;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.update(|window, _| chat.is_focused(window)));
    }

    /// Given a dialog open, when something new is given the keys as it closes, then it has them still.
    #[gpui::test]
    fn what_a_dialog_leads_to_keeps_the_keys(cx: &mut TestAppContext) {
        let (it, cx) = dialogs(cx);
        opened(&it, false, cx);
        let new = cx.update(|_, cx| cx.focus_handle());
        it.update_in(cx, |d, window, cx| {
            d.over.pop();
            d.beside = Some(new.clone());
            window.focus(&new, cx);
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.update(|window, _| new.is_focused(window)));
    }
}
