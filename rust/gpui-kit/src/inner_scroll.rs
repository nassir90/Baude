//! A box that scrolls inside a page that does, neither keeping the wheel from the other: the box takes it while it can
//! scroll that way, and at its ends (or with nothing to scroll) the page does.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, ParentElement, Pixels, ScrollHandle, ScrollEvent,
    StatefulInteractiveElement, Styled, Window, div, px,
};

type Wheel = Box<dyn Fn(&ScrollEvent, &mut Window, &mut App)>;

/// The wheel's listeners for a box that scrolls by handle: the first for what's in it (told before the box scrolls,
/// whether it will), the second for what's round it (the wheel stopped there if the box took it).
pub fn wheel(handle: &ScrollHandle) -> (Wheel, Wheel) {
    let taken = Rc::new(Cell::new(false));
    let (decide, stop) = (taken.clone(), taken);
    let peek = handle.clone();
    (
        Box::new(move |ev, window, _| {
            let dy = ev.delta.pixel_delta(window.line_height()).y;
            let (at, most) = (peek.offset().y, peek.max_offset().y);
            decide.set(most > px(0.) && ((dy > px(0.) && at < px(0.)) || (dy < px(0.) && -at < most)));
        }),
        Box::new(move |_, _, cx| {
            if stop.replace(false) {
                cx.stop_propagation();
            }
        }),
    )
}

/// child in a box as tall as it is, up to most: past that it scrolls there.
pub fn inner_scroll(id: ElementId, most: Pixels, child: AnyElement, window: &mut Window, cx: &mut App) -> gpui::Div {
    let handle = window.use_keyed_state(ElementId::from((id.clone(), "scroll")), cx, |_, _| ScrollHandle::new()).read(cx).clone();
    let (inside, round) = wheel(&handle);
    div()
        .relative()
        .w_full()
        .on_scroll(round)
        .child(div().id(id).w_full().max_h(most).overflow_y_scroll().track_scroll(&handle).child(div().w_full().on_scroll(inside).child(crate::text::scrolling_box(handle.clone(), child))))
        .child(
            div().absolute().inset_0().child(
                crate::scroll::Scrollbar::vertical(&handle).scrollbar_show(crate::scroll::ScrollbarShow::Scrolling),
            ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, IntoElement, Modifiers, MouseButton, Render, TestAppContext, point};

    /// Lines, each a link, in a box 100 px tall with a page under it.
    struct Page;

    impl Render for Page {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let lines = (0..40).map(|n| format!("[line {n}](line:{n})")).collect::<Vec<_>>().join("\n\n");
            let text = crate::text::TextView::markdown("lines", lines, window, cx).selectable(true).into_any_element();
            div().size_full().text_size(px(16.)).line_height(px(20.)).child(inner_scroll("box".into(), px(100.), text, window, cx))
        }
    }

    #[gpui::test]
    fn lines_past_the_boxs_end_take_no_click(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let opened = Rc::new(std::cell::RefCell::new(Vec::new()));
        let heard = opened.clone();
        crate::text::set_link_opener(move |url, _, _| { heard.borrow_mut().push(url.to_owned()); true });
        let (_, cx) = cx.add_window_view(|_, _| Page);
        cx.run_until_parked();
        // (one in the box opens; those laid out under the box's end don't, nor can a drag there select them)
        cx.simulate_click(point(px(10.), px(10.)), Modifiers::default());
        assert_eq!(opened.take(), ["line:0"]);
        for y in (110..400).step_by(7) {
            cx.simulate_click(point(px(10.), px(y as f32)), Modifiers::default());
        }
        assert_eq!(opened.take(), [""; 0]);
        cx.simulate_mouse_down(point(px(5.), px(150.)), MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(point(px(60.), px(320.)), MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(point(px(60.), px(320.)), MouseButton::Left, Modifiers::default());
        let id = cx.update(|window, _| window.window_handle().window_id());
        assert!(cx.update(|_, cx| crate::text::selected_text_view(id, cx)).is_none());
    }
}
