//! A box that scrolls inside a page that does, neither keeping the wheel from the other: the box takes it while it can
//! scroll that way, and at its ends (or with nothing to scroll) the page does.

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Pixels, ScrollHandle, ScrollEvent,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _, px,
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
            let gpui::Point { x: dx, y: dy } = ev.delta.pixel_delta(window.line_height());
            let (at, most) = (peek.offset().y, peek.max_offset().y);
            // (turned sideways, over lines wider than the box: its own, the page doesn't drift up or down with it)
            if dx.abs() > dy.abs() && peek.max_offset().x > px(0.) {
                return decide.set(true);
            }
            decide.set(most > px(0.) && ((dy > px(0.) && at < px(0.)) || (dy < px(0.) && -at < most)));
        }),
        Box::new(move |_, _, cx| {
            if stop.replace(false) {
                cx.stop_propagation();
            }
        }),
    )
}

thread_local! {
    static CODE_WRAPS: Cell<bool> = const { Cell::new(false) };
}

/// Whether code's long lines wrap at the width of the box it's in (the person's setting), or keep to a line each and
/// scroll sideways there. Every box of code drawn from now on follows it.
pub fn set_code_wraps(on: bool) {
    CODE_WRAPS.set(on);
}

pub fn code_wraps() -> bool {
    CODE_WRAPS.get()
}

/// How far up a box's foot its sideways scrollbar reaches.
const BAR: f32 = 10.;

/// Code's lines in on, the box they're drawn in (its fill, its padding, how tall it may be: the caller's), which scrolls
/// by handle: up and down past its height, and sideways where its lines don't wrap (set_code_wraps). What's returned is
/// the size of the box, for a corner to be laid over.
pub fn code_scroll(on: gpui::Stateful<Div>, handle: &ScrollHandle, lines: impl IntoElement) -> Div {
    let (inside, round) = wheel(handle);
    let lines = div().on_scroll(inside).child(lines);
    let on = on.track_scroll(handle);
    let wraps = code_wraps();
    div()
        .relative()
        .on_scroll(round)
        .child(if wraps {
            on.child(lines)
        } else {
            // (as wide as its longest line, the box if that's wider; a wheel turned up or down is never taken for a
            // sideways one)
            let on = on.flex().items_start().overflow_x_scroll().restrict_scroll_to_axis().whitespace_nowrap();
            on.child(lines.flex_none().min_w_full())
        })
        .when(!wraps, |el| {
            el.child(
                div().absolute().left_0().right_0().bottom_0().h(px(BAR)).child(
                    crate::scroll::Scrollbar::horizontal(handle).scrollbar_show(crate::scroll::ScrollbarShow::Scrolling),
                ),
            )
        })
}

/// child in a box as tall as it is, up to most: past that it scrolls there.
pub fn inner_scroll(id: ElementId, most: Pixels, child: AnyElement, window: &mut Window, cx: &mut App) -> gpui::Div {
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
