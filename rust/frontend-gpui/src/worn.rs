//! A part of a window drawn in colours of its own, in the place of the window's: an Inbox ask on a theme's paper, all
//! of it (its words, links, tables, fields and buttons) in what reads on that paper, light or dark as the window is.

use baude_theme::skin::{luminance_of, readable_at, readable_color};
use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, Pixels, Window,
};
use gpui_kit::{Theme, ThemeMode, theme::ThemeColor};

use crate::{accent::color, skin::hsla};

/// What a sheet is printed on and in: its paper, its words, its quieter words, and its first button.
#[derive(Clone, Copy, Debug)]
pub struct Inks {
    pub paper: Hsla,
    pub ink: Hsla,
    pub dim: Hsla,
    /// Its fill and its words; None: the window's own (its accent).
    pub button: Option<(Hsla, Hsla)>,
}

/// The window's theme as it's worn on a sheet: its sizes and fonts, the sheet's colours. Links (the window's own) and
/// colours with a meaning are moved toward the ink until they read there: 4.5:1, and 3:1 for the marks.
pub fn theme(window: &Theme, sheet: Inks) -> Theme {
    let Inks { paper, ink, dim, button } = sheet;
    let (button, button_ink) = button.unwrap_or((window.primary, window.primary_foreground));
    let dark = luminance_of(color(paper)) < 0.2;
    let words = |c: Hsla| hsla(readable_color(color(c), color(paper), color(ink)));
    let mark = |c: Hsla| hsla(readable_at(3., color(c), color(paper), color(ink)));
    // (a text box, a table: lighter than light paper, the ink's tint on dark)
    let field = if dark { ink.opacity(0.12) } else { gpui::white().opacity(0.55) };
    let link = words(window.link);
    let was = window.colors;
    let colors = ThemeColor {
        background: paper,
        foreground: ink,
        muted_foreground: words(dim),
        border: ink.opacity(0.18),
        // (a box not ticked, a text box's edge: seen)
        input: ink.opacity(0.4),
        list: field,
        list_hover: ink.opacity(0.05),
        muted: ink.opacity(0.07),
        accent: ink.opacity(0.08),
        accent_foreground: ink,
        secondary: ink.opacity(0.1),
        secondary_hover: ink.opacity(0.15),
        secondary_active: ink.opacity(0.2),
        secondary_foreground: ink,
        popover: paper,
        popover_foreground: ink,
        caret: ink,
        primary: button,
        primary_hover: paper.blend(button.opacity(0.9)),
        primary_active: Hsla { l: button.l * 0.9, ..button },
        primary_foreground: button_ink,
        ring: mark(was.ring),
        link,
        link_hover: link,
        link_active: link,
        danger: mark(was.danger),
        success: mark(was.success),
        warning: mark(was.warning),
        info: mark(was.info),
        scrollbar_thumb: ink.opacity(0.3),
        scrollbar_thumb_hover: ink.opacity(0.45),
        ..was
    };
    let mode = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    let mut worn = Theme { colors, mode, table_fill: Some(field), ..window.clone() };
    if mode != window.mode {
        // (code's colours too: those of the mode the sheet reads as)
        let other = if dark { window.dark_theme.clone() } else { window.light_theme.clone() };
        let mut of = window.clone();
        of.apply_config(&other);
        worn.highlight_theme = of.highlight_theme;
    }
    worn
}

/// What's built from here to put_back is in this theme. The window's, returned.
pub fn put_on(theme: &Theme, cx: &mut App) -> Theme {
    std::mem::replace(Theme::global_mut(cx), theme.clone())
}

pub fn put_back(window: Theme, cx: &mut App) {
    *Theme::global_mut(cx) = window;
}

/// child laid out and drawn in theme: what it's made of asks the theme for its colours as it's drawn.
pub fn worn(theme: Theme, child: impl IntoElement) -> Worn {
    Worn { theme, child: child.into_any_element() }
}

pub struct Worn {
    theme: Theme,
    child: AnyElement,
}

impl Worn {
    fn wearing<R>(&mut self, cx: &mut App, then: impl FnOnce(&mut AnyElement, &mut App) -> R) -> R {
        let window = put_on(&self.theme, cx);
        let done = then(&mut self.child, cx);
        put_back(window, cx);
        done
    }
}

impl Element for Worn {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.wearing(cx, |child, cx| child.request_layout(window, cx)), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.wearing(cx, |child, cx| child.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.wearing(cx, |child, cx| child.paint(window, cx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Hsla, b: Hsla) -> f64 {
        let (a, b) = (luminance_of(color(a)), luminance_of(color(b)));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn words_links_and_marks_read_on_cream_kraft_and_evergreen_from_a_light_or_a_dark_window() {
        let at = |c: u32| -> Hsla { gpui::rgb(c).into() };
        for window in [ThemeColor::light(), ThemeColor::dark()] {
            let mut window = Theme::from(&*window);
            // (a gold link: all but unseen on cream)
            window.colors.link = at(0xffd36b);
            for (paper, ink, dim) in [(0xf6eedb, 0x2a1d14, 0x7a6a58), (0xc4a074, 0x3a2614, 0x6b5034), (0x1f4a33, 0xf6f1e6, 0xb8c8b8)] {
                let sheet = Inks { paper: at(paper), ink: at(ink), dim: at(dim), button: Some((at(0xb81a22), at(0xfff8ec))) };
                let worn = theme(&window, sheet);
                assert!(contrast(worn.link, worn.background) >= 4.5);
                assert!(contrast(worn.muted_foreground, worn.background) >= 4.5);
                assert!(contrast(worn.danger, worn.background) >= 2.95);
                assert_eq!(worn.mode.is_dark(), paper == 0x1f4a33);
                assert!(worn.table_fill.is_some());
            }
        }
    }
}
