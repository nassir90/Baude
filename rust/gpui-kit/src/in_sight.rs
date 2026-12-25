//! What Tab lands on kept in sight: a control that's a stop of its says where it is while it has the focus, and the page
//! it's scrolled in goes there (BaudeInternal#830).

use std::cell::{Cell, RefCell};

use gpui::{
    Bounds, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, KeyContext, ParentElement as _, Pixels,
    ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, WeakFocusHandle, Window, canvas,
    div, point, px, transparent_black,
};

/// What's kept between a control and the page's edge.
const MARGIN: Pixels = px(24.);
/// How wide a stop's ring is.
const RING: Pixels = px(2.);
/// A stop's own name among the contexts of what has the focus.
const STOP: &str = "Stop";

thread_local! {
    /// Where what has the focus is, in the page being drawn.
    static AT: Cell<Option<Bounds<Pixels>>> = const { Cell::new(None) };
    /// What a page went to last: gone to once, so a page can be scrolled away from it.
    static LAST: RefCell<Option<WeakFocusHandle>> = const { RefCell::new(None) };
}

/// Laid over what has the focus: says where that is.
pub(crate) fn here() -> impl IntoElement {
    canvas(|bounds, _, _| AT.set(Some(bounds)), |_, _, _, _| {}).absolute().inset_0()
}

fn has_focus(name: &SharedString, window: &Window) -> bool {
    window.last_input_was_keyboard() && window.context_stack().iter().any(|c| c.get(STOP) == Some(name))
}

/// A control drawn by hand made a stop of Tab's, as a button is: id its own, ring drawn 2 wide just inside its edge
/// (which takes that from its padding) while it's reached by keyboard. Enter and Space press it.
pub fn stop(control: Stateful<Div>, id: &ElementId, ring: Hsla) -> Stateful<Div> {
    let name = SharedString::from(id.to_string());
    let mut context = KeyContext::default();
    context.set(STOP, name.clone());
    control
        .relative()
        .key_context(context)
        .tab_index(0)
        .border(RING)
        .border_color(transparent_black())
        .focus_visible(move |s| s.border_color(ring))
        .child(
            canvas(
                move |bounds, window, _| {
                    if has_focus(&name, window) {
                        AT.set(Some(bounds));
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset(-RING),
        )
}

/// A page that scrolls, its place kept by scroll: it goes to what Tab lands on in it.
pub fn follows(page: Stateful<Div>, scroll: &ScrollHandle) -> Div {
    let handle = scroll.clone();
    let goes = canvas(
        move |_, window, cx| {
            let at = AT.take();
            if !window.last_input_was_keyboard() {
                return;
            }
            let now = window.focused(cx).map(|f| f.downgrade());
            if LAST.replace(now.clone()) == now {
                return;
            }
            let Some(at) = at else { return };
            let view = handle.bounds();
            let over = (view.top() + MARGIN - at.top()).max(px(0.));
            let under = (at.bottom() + MARGIN - view.bottom()).max(px(0.));
            let was = handle.offset();
            let to = (was.y + if over > px(0.) { over } else { -under }).clamp(-handle.max_offset().y, px(0.));
            if to != was.y {
                handle.set_offset(point(was.x, to));
                window.defer(cx, |window, _| window.refresh());
            }
        },
        |_, _, _, _| {},
    );
    div()
        .size_full()
        .flex()
        .flex_col()
        // (what has the focus before it, its dialog's own ×, isn't in it)
        .child(canvas(|_, _, _| AT.set(None), |_, _, _, _| {}).absolute())
        .child(page.track_scroll(scroll).child(goes.absolute()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, Context, Modifiers, Render, ScrollDelta, ScrollWheelEvent, TestAppContext};
    use std::rc::Rc;

    struct Page {
        scroll: ScrollHandle,
        pressed: Rc<Cell<Option<usize>>>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let row = |i: usize| {
                let (id, pressed) = (ElementId::from(("row", i)), self.pressed.clone());
                stop(div().id(id.clone()).flex_shrink_0().h(px(100.)).w(px(100.)), &id, gpui::black())
                    .on_click(move |_, _, _| pressed.set(Some(i)))
            };
            let page = div().id("page").h(px(300.)).flex().flex_col().overflow_y_scroll().children((0..10).map(row));
            div().size_full().child(follows(page, &self.scroll))
        }
    }

    /// Given a page longer than its room, when Tab goes on past what's in sight, then the page goes to what it landed on,
    /// and back up with Shift+Tab; scrolled away by hand, it stays there; Enter presses what has the focus.
    #[gpui::test]
    fn a_page_goes_to_what_tab_lands_on(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (scroll, pressed) = (ScrollHandle::new(), Rc::new(Cell::new(None)));
        let page = Page { scroll: scroll.clone(), pressed: pressed.clone() };
        let (_, cx) = cx.add_window_view(|window, cx| crate::Root::new(cx.new(|_| page), window, cx));
        cx.run_until_parked();
        let press = |cx: &mut gpui::VisualTestContext, key: &'static str| {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
        };
        // (each row 100 tall in a room of 300: what's in sight of the nth, 24 round it)
        cx.update(|window, cx| window.focus_next(cx));
        press(cx, "tab");
        assert_eq!(scroll.offset().y, px(0.), "the first two are in sight");
        for _ in 0..3 {
            press(cx, "tab");
        }
        assert_eq!(scroll.offset().y, px(300. - 500. - 24.), "the fifth's end, and a little under it");
        for _ in 0..3 {
            press(cx, "shift-tab");
        }
        assert_eq!(scroll.offset().y, px(-100. + 24.), "the second's top");
        cx.simulate_event(ScrollWheelEvent { position: point(px(50.), px(50.)), delta: ScrollDelta::Pixels(point(px(0.), px(-400.))), modifiers: Modifiers::default(), ..Default::default() });
        cx.run_until_parked();
        let there = scroll.offset().y;
        assert!(there < px(-400.));
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse("enter").unwrap() });
        cx.run_until_parked();
        assert_eq!((pressed.get(), scroll.offset().y), (Some(1), there));
    }
}
