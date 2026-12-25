//! A box that scrolls inside a page that does, neither keeping the wheel from the other: the box takes it while it can
//! scroll that way, and at its ends (or with nothing to scroll) the page does.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, AppContext as _, ElementId, InteractiveElement, IntoElement, ParentElement, Pixels, ScrollHandle, ScrollWheelEvent,
    StatefulInteractiveElement, Styled, Window, div, px,
};

type Wheel = Box<dyn Fn(&ScrollWheelEvent, &mut Window, &mut App)>;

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
pub fn inner_scroll(id: impl Into<ElementId>, most: Pixels, child: AnyElement, window: &mut Window, cx: &mut App) -> impl IntoElement + use<> {
    let id = id.into();
    let handle = window.use_keyed_state(ElementId::from((id.clone(), "scroll")), cx, |_, _| ScrollHandle::new()).read(cx).clone();
    let (inside, round) = wheel(&handle);
    div()
        .relative()
        .w_full()
        .on_scroll(round)
        .child(div().id(id).w_full().max_h(most).overflow_y_scroll().track_scroll(&handle).child(div().w_full().on_scroll(inside).child(child)))
        .child(
            div().absolute().inset_0().child(
                crate::scroll::Scrollbar::vertical(&handle).scrollbar_show(crate::scroll::ScrollbarShow::Scrolling),
            ),
        )
}
