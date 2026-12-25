//! A window's header bar as libadwaita draws one (the gtk-rs windows' AdwHeaderBar): 46px high, what's at its start
//! and end, its title centred over the window, and on Linux and Windows the round window buttons at its end. It moves
//! the window when dragged, zooms it on a double click and opens the window menu on a right click.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce,
    StatefulInteractiveElement, Styled, Window, WindowControlArea, div, prelude::FluentBuilder, px,
};
use gpui_kit::{ActiveTheme, Icon, IconName};

pub const HEIGHT: f32 = 46.;

/// Where a header's own buttons start: on a Mac past the window's close, minimise and zoom buttons (19 in, 14 wide,
/// 9 apart: gpui_kit::TitleBar's traffic_light_position), with GTK's gap after them; full screen, or elsewhere, the
/// bar's edge.
pub fn start_inset(fullscreen: bool) -> f32 {
    if cfg!(target_os = "macos") && !fullscreen { 91. } else { 8. }
}

#[derive(IntoElement, Default)]
pub struct Header {
    start: Vec<AnyElement>,
    title: Option<AnyElement>,
    /// The title as wide as the bar leaves it (fill_title).
    fill: bool,
    /// No window buttons of its own (a bar over a window that has them: ☰ → Terminal's).
    bare: bool,
    end: Vec<AnyElement>,
    /// Told the bar's width as it's drawn (width_to).
    width_to: Option<Rc<Cell<f32>>>,
}

impl Header {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn start(mut self, el: impl IntoElement) -> Self {
        self.start.push(el.into_any_element());
        self
    }

    pub fn title(mut self, el: impl IntoElement) -> Self {
        self.title = Some(el.into_any_element());
        self
    }

    /// A title as wide as the bar leaves it, centred, as libadwaita centres its title widget: the bar's width less
    /// the wider end's on both sides (its ends measured as they're drawn), a gap either side. Where that's under FILL_MIN,
    /// off centre in what the ends leave, never under their buttons.
    pub fn fill_title(mut self, el: impl IntoElement) -> Self {
        self.title = Some(el.into_any_element());
        self.fill = true;
        self
    }

    /// The bar's own width kept in cell as it's drawn, the window drawn again as it changes: for a bar with fill_title
    /// whose ends say less where there's less of it (the bar's, not the window's: a pane's is narrower).
    pub fn width_to(mut self, cell: Rc<Cell<f32>>) -> Self {
        self.width_to = Some(cell);
        self
    }

    /// No minimise, maximise and close of its own on Linux and Windows: a bar drawn over a window's own (a view over
    /// it, as ☰ → Terminal's), whose close would close that window.
    pub fn bare(mut self) -> Self {
        self.bare = true;
        self
    }

    pub fn end(mut self, el: impl IntoElement) -> Self {
        self.end.push(el.into_any_element());
        self
    }
}

struct Moving(bool);

/// A filled title's narrowest while the ends leave it as much.
pub const FILL_MIN: f32 = 160.;
/// The gap either side of a filled title.
const FILL_GAP: f32 = 8.;

/// The bar's width and its ends' as last drawn (fill_title's).
#[derive(Default, Clone, Copy, PartialEq)]
struct Ends {
    bar: f32,
    start: f32,
    end: f32,
}

impl gpui::Render for Ends {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
    }
}

/// A filled title's width, and how far right of the bar's middle it goes, from the bar's width and its ends'.
fn fill_place(ends: Ends) -> (f32, f32) {
    // (not drawn yet: nothing measured)
    if ends.bar == 0. {
        return (FILL_MIN, 0.);
    }
    let room = (ends.bar - ends.start - ends.end - 2. * FILL_GAP).max(0.);
    let width = (ends.bar - 2. * ends.start.max(ends.end) - 2. * FILL_GAP).max(FILL_MIN).min(room);
    let centred = (ends.bar - width) / 2.;
    let left = centred.min(ends.bar - ends.end - FILL_GAP - width).max(ends.start + FILL_GAP);
    (width, left - centred)
}

impl gpui::Render for Moving {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
    }
}

/// One of the window's buttons: a 24px circle a tenth of the ink, its icon in it.
fn control(id: &'static str, icon: IconName, area: WindowControlArea, cx: &App, act: fn(&mut Window)) -> impl IntoElement {
    let ink = cx.theme().foreground;
    div()
        .id(ElementId::from(id))
        .size(px(24.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(ink.opacity(0.1))
        .hover(|el| el.bg(ink.opacity(0.15)))
        .active(|el| el.bg(ink.opacity(0.25)))
        .window_control_area(area)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .cursor_pointer().on_click(move |_, window, cx| {
            cx.stop_propagation();
            act(window);
        })
        .child(Icon::new(icon).size(px(16.)).text_color(ink))
}

impl RenderOnce for Header {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let moving = window.use_state(cx, |_, _| Moving(false));
        let controls = !cfg!(target_os = "macos") && !self.bare;
        let maximized = window.is_maximized();
        let ends = window.use_state(cx, |_, _| Ends::default());
        let fill = self.fill;
        let (width, aside) = fill_place(*ends.read(cx));
        let has_title = self.title.is_some();
        let measure = ends.clone();
        let width_to = self.width_to;
        div()
            // (the ends measured as they're drawn: the filled title's width drawn again where they've changed)
            .when(fill, |el| {
                el.on_children_prepainted(move |bounds, window, cx| {
                    let skip = usize::from(has_title);
                    let (Some(start), Some(end)) = (bounds.get(skip), bounds.get(skip + 2)) else { return };
                    let bar = f32::from(end.right() - start.left());
                    let now = Ends { bar, start: f32::from(start.size.width), end: f32::from(end.size.width) };
                    if let Some(cell) = &width_to {
                        cell.set(bar);
                    }
                    if *measure.read(cx) != now {
                        // (drawn again with it: refresh does nothing mid-draw, so the next frame's asked for)
                        measure.update(cx, |e, cx| {
                            *e = now;
                            cx.notify();
                        });
                        window.on_next_frame(|window, _| window.refresh());
                    }
                })
            })
            .id("header")
            .flex_shrink_0()
            .relative()
            .w_full()
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .window_control_area(WindowControlArea::Drag)
            .on_click(|ev, window, _| {
                if ev.click_count() == 2 {
                    if cfg!(target_os = "macos") {
                        window.titlebar_double_click()
                    } else {
                        window.zoom_window()
                    }
                }
            })
            .on_mouse_down(MouseButton::Right, |ev, window, _| window.show_window_menu(ev.position))
            .on_mouse_down(MouseButton::Left, window.listener_for(&moving, |m, _, _, _| m.0 = true))
            .on_mouse_up(MouseButton::Left, window.listener_for(&moving, |m, _, _, _| m.0 = false))
            .on_mouse_down_out(window.listener_for(&moving, |m, _, _, _| m.0 = false))
            .on_mouse_move(window.listener_for(&moving, |m, _, window, _| {
                // (a menu opened by the press, dragged to its item: not the window's drag)
                if std::mem::take(&mut m.0) && !gpui_kit::press::held(window) {
                    window.start_window_move();
                }
            }))
            .children(self.title.map(|t| {
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .child(if fill { div().relative().left(px(aside)).w(px(width)).overflow_hidden().child(t).into_any_element() } else { t })
            }))
            .child(div().pl(px(start_inset(window.is_fullscreen()))).flex().items_center().gap_1().children(self.start))
            .child(div().flex_1())
            .child(
                div()
                    .pr(px(if controls { 12. } else { 6. }))
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(self.end)
                    .when(controls, |el| {
                        el.child(
                            div()
                                .pl(px(6.))
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(control("minimize", IconName::WindowMinimize, WindowControlArea::Min, cx, |w| w.minimize_window()))
                                .child(control(
                                    "maximize",
                                    if maximized { IconName::WindowRestore } else { IconName::WindowMaximize },
                                    WindowControlArea::Max,
                                    cx,
                                    |w| w.zoom_window(),
                                ))
                                .child(control("close", IconName::WindowClose, WindowControlArea::Close, cx, |w| w.remove_window())),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filled_title_is_centred_while_it_fits_and_never_under_the_ends() {
        let place = |bar, start, end| fill_place(Ends { bar, start, end });
        assert_eq!(place(1200., 100., 300.), (1200. - 600. - 16., 0.), "room: centred");
        // (its narrowest, still clear of the ends in the middle)
        assert_eq!(place(696., 100., 260.), (FILL_MIN, 0.));
        for bar in 416..1200 {
            let bar = bar as f32;
            let (width, aside) = place(bar, 100., 300.);
            let left = (bar - width) / 2. + aside;
            assert!(left >= 100. + FILL_GAP - 0.01, "{bar}: {left} is under the start");
            assert!(left + width <= bar - 300. - FILL_GAP + 0.01, "{bar}: {} is under the end", left + width);
            assert!(width >= FILL_MIN.min(bar - 416.) - 0.01, "{bar}: narrower than what's left");
        }
    }
}
