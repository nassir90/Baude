//! A window's header bar as libadwaita draws one (the gtk-rs windows' AdwHeaderBar): 46px high, what's at its start
//! and end, its title centred over the window, and on Linux and Windows the round window buttons at its end. It moves
//! the window when dragged, zooms it on a double click and opens the window menu on a right click.

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, RenderOnce,
    StatefulInteractiveElement, Styled, Window, WindowControlArea, div, prelude::FluentBuilder, px,
};
use gpui_component::{ActiveTheme, Icon, IconName};

pub const HEIGHT: f32 = 46.;

#[derive(IntoElement, Default)]
pub struct Header {
    start: Vec<AnyElement>,
    title: Option<AnyElement>,
    middle: Option<AnyElement>,
    end: Vec<AnyElement>,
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

    /// What fills the bar between its start and its end (Emission's address), in place of a centred title.
    pub fn middle(mut self, el: impl IntoElement) -> Self {
        self.middle = Some(el.into_any_element());
        self
    }

    pub fn end(mut self, el: impl IntoElement) -> Self {
        self.end.push(el.into_any_element());
        self
    }
}

struct Moving(bool);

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
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            act(window);
        })
        .child(Icon::new(icon).size(px(16.)).text_color(ink))
}

impl RenderOnce for Header {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let moving = window.use_state(cx, |_, _| Moving(false));
        let controls = !cfg!(target_os = "macos");
        let maximized = window.is_maximized();
        div()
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
                if m.0 {
                    m.0 = false;
                    window.start_window_move();
                }
            }))
            .children(self.title.map(|t| div().absolute().inset_0().flex().flex_col().items_center().justify_center().child(t)))
            .child(div().pl(px(6.)).flex().items_center().gap_1().children(self.start))
            .child(match self.middle {
                Some(middle) => div().flex_1().min_w_0().px(px(6.)).child(middle),
                None => div().flex_1(),
            })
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
