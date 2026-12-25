//! A box that scrolls inside a page that does, neither keeping the wheel from the other: the box takes it while it can
//! scroll that way, and at its ends (or with nothing to scroll) the page does.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Pixels, Point, ScrollHandle, ScrollEvent,
    StatefulInteractiveElement, Styled, Window, WindowId, div, prelude::FluentBuilder as _, px,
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
    static CODE_WRAPS: Cell<bool> = const { Cell::new(true) };
}

/// Whether code's long lines wrap at the width of the box it's in (the person's setting), or keep to a line each and
/// scroll sideways there. Every box of code drawn from now on follows it.
pub fn set_code_wraps(on: bool) {
    CODE_WRAPS.set(on);
}

pub fn code_wraps() -> bool {
    CODE_WRAPS.get()
}

/// A box's sideways scrollbar: how tall, and how far of it is under the box's foot. What's left is in the box's padding
/// (8 px at least), clear of its last line.
const BAR: f32 = 10.;
const BAR_UNDER: f32 = 2.;

thread_local! {
    /// The boxes of code drawn now, by their windows (each let go of once it's a frame undrawn).
    static BOXES: RefCell<Vec<(WindowId, Weak<ScrollHandle>)>> = const { RefCell::new(Vec::new()) };
}

/// The first of a window's boxes of code with lines wider than it is that fits.
fn wide_box(window: WindowId, fits: impl Fn(&ScrollHandle) -> bool) -> Option<ScrollHandle> {
    BOXES.with_borrow(|all| {
        let drawn = all.iter().filter(|(of, _)| *of == window).filter_map(|(_, b)| b.upgrade());
        drawn.map(|b| (*b).clone()).find(|b| b.max_offset().x > px(0.) && fits(b))
    })
}

/// What a place in a window's text moves by as the box of code it's in scrolls sideways: for an end of a selection to stay
/// on its letter.
#[derive(Clone, Default)]
pub struct Aside(Option<(ScrollHandle, Pixels)>);

impl Aside {
    /// Of the place at pos now.
    pub fn at(window: WindowId, pos: Point<Pixels>) -> Self {
        Self(wide_box(window, |b| b.bounds().contains(&pos)).map(|b| { let x = b.offset().x; (b, x) }))
    }

    /// How far across it's moved since.
    pub fn moved(&self) -> Pixels {
        self.0.as_ref().map_or(px(0.), |(b, was)| b.offset().x - *was)
    }
}

/// A box's text at found (find's current match) brought into sight across it, if that's past its side: whether it scrolled.
pub fn reveal_across(inside: &ScrollHandle, found: gpui::Bounds<Pixels>) -> bool {
    let (on, at) = (inside.bounds(), inside.offset());
    if found.left() >= on.left() && found.right() <= on.right() {
        return false;
    }
    let x = (at.x + on.left() + on.size.width / 3. - found.left()).clamp(-inside.max_offset().x, px(0.));
    inside.set_offset(gpui::point(x, at.y));
    x != at.x
}

/// Code's lines in on, the box they're drawn in (its fill, its padding, how tall it may be: the caller's), which scrolls
/// by handle: up and down past its height, and sideways where its lines don't wrap (set_code_wraps). What's returned is
/// the size of the box, for a corner to be laid over.
pub fn code_scroll(
    mut on: gpui::Stateful<Div>, handle: &ScrollHandle, lines: impl IntoElement, window: &mut Window, cx: &mut App,
) -> Div {
    let (inside, round) = wheel(handle);
    let lines = div().child(crate::text::scrolling_box(handle.clone(), lines));
    // (its own scrollbar's: two boxes in one message shared one's state, and a drag of the second's moved the first)
    let id = on.interactivity().element_id.clone().unwrap_or_else(|| "code".into());
    let drawn = ElementId::from((id.clone(), "drawn"));
    window.use_keyed_state(drawn, cx, |window, _| {
        let drawn = Rc::new(handle.clone());
        BOXES.with_borrow_mut(|all| {
            all.retain(|(_, b)| b.strong_count() > 0);
            all.push((window.window_handle().window_id(), Rc::downgrade(&drawn)));
        });
        drawn
    });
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
        // (over all of the box, its padding too: painted after it, so told before it scrolls)
        .child(div().absolute().inset_0().on_scroll(inside))
        .when(!wraps, |el| {
            el.child(
                div().absolute().left_0().right_0().bottom(px(-BAR_UNDER)).h(px(BAR)).child(
                    crate::scroll::Scrollbar::horizontal(handle)
                        .id((id, "bar"))
                        .scrollbar_show(crate::scroll::ScrollbarShow::Scrolling),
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

#[cfg(test)]
mod code_tests {
    use super::*;
    use gpui::{Context, Modifiers, Render, ScrollDelta, TestAppContext, TouchPhase, point};

    /// A page that scrolls, with a box of code at its top: 300 px wide, at most 100 tall.
    struct Page { page: ScrollHandle, code: ScrollHandle, text: &'static str }

    impl Render for Page {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let code = div().id("code").max_h(px(100.)).overflow_y_scroll().text_size(px(12.)).line_height(px(20.));
            div().id("page").w(px(300.)).h(px(400.)).overflow_y_scroll().track_scroll(&self.page)
                .child(code_scroll(code, &self.code, gpui::StyledText::new(self.text), window, cx))
                .child(div().h(px(2000.)))
        }
    }

    const LONG: &str = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen\nshort";

    fn page<'a>(text: &'static str, wraps: bool, cx: &'a mut TestAppContext) -> (ScrollHandle, ScrollHandle, &'a mut gpui::VisualTestContext) {
        cx.update(crate::init);
        set_code_wraps(wraps);
        let (page, code) = (ScrollHandle::new(), ScrollHandle::new());
        let (_, cx) = cx.add_window_view(|_, _| Page { page: page.clone(), code: code.clone(), text });
        cx.run_until_parked();
        (page, code, cx)
    }

    fn turn(x: f32, y: f32, cx: &mut gpui::VisualTestContext) {
        cx.simulate_event(ScrollEvent {
            position: point(px(20.), px(10.)), delta: ScrollDelta::Pixels(point(px(x), px(y))),
            modifiers: Modifiers::default(), touch_phase: TouchPhase::Moved, ..Default::default()
        });
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_long_line_wraps_at_the_box_or_scrolls_sideways_in_it(cx: &mut TestAppContext) {
        let (_, code, _) = page(LONG, true, cx);
        assert_eq!(code.max_offset().x, px(0.));
        let wrapped = code.bounds().size;
        let (_, code, cx) = page(LONG, false, cx);
        let kept = code.bounds().size;
        // (no wider for its line, and shorter: a line each)
        assert_eq!((kept.width, kept.height), (px(300.), px(40.)));
        assert_eq!(wrapped.width, px(300.));
        assert!(wrapped.height > kept.height);
        let most = code.max_offset().x;
        assert!(most > px(100.), "{most}");
        turn(-60., 0., cx);
        assert_eq!(code.offset().x, px(-60.));
    }

    #[gpui::test]
    fn a_wheel_over_lines_not_wrapped_scrolls_the_page_when_turned_down(cx: &mut TestAppContext) {
        let (page, code, cx) = page(LONG, false, cx);
        turn(0., -20., cx);
        assert_eq!((code.offset(), page.offset().y), (point(px(0.), px(0.)), px(-20.)));
        // (sideways with a little down in it: the box's alone)
        turn(-40., -5., cx);
        assert_eq!((code.offset(), page.offset().y), (point(px(-40.), px(0.)), px(-20.)));
    }

    #[gpui::test]
    fn code_taller_than_its_box_scrolls_both_ways(cx: &mut TestAppContext) {
        const TALL: &str = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen\n2\n3\n4\n5\n6\n7\n8\n9";
        let (page, code, cx) = page(TALL, false, cx);
        assert_eq!((code.bounds().size.height, code.max_offset().y), (px(100.), px(80.)));
        turn(0., -30., cx);
        turn(-30., 0., cx);
        assert_eq!((code.offset(), page.offset().y), (point(px(-30.), px(-30.)), px(0.)));
    }

    /// Two boxes of code in one view, as a message's, their text a view's.
    struct Two(&'static str);

    impl Render for Two {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(300.)).text_size(px(16.)).child(crate::text::TextView::markdown("two", self.0, window, cx).selectable(true))
        }
    }

    const TWO: &str = "```\none two three four five six seven eight nine ten eleven twelve thirteen\n```\n\n```\none two three four five six seven eight nine ten eleven twelve fourteen\n```";

    fn boxes(cx: &mut gpui::VisualTestContext) -> Vec<ScrollHandle> {
        let id = cx.update(|window, _| window.window_handle().window_id());
        let mut all: Vec<_> = BOXES.with_borrow(|all| all.iter().filter(|(of, _)| *of == id).filter_map(|(_, b)| b.upgrade()).map(|b| (*b).clone()).collect());
        all.sort_by_key(|b| b.bounds().top());
        all
    }

    fn two(cx: &mut TestAppContext) -> (gpui::Entity<Two>, &mut gpui::VisualTestContext) {
        cx.update(crate::init);
        set_code_wraps(false);
        let (view, cx) = cx.add_window_view(|_, _| Two(TWO));
        cx.run_until_parked();
        (view, cx)
    }

    #[gpui::test]
    fn each_boxs_bar_is_its_own_and_clear_of_the_last_line(cx: &mut TestAppContext) {
        let (_, cx) = two(cx);
        let [a, b] = &boxes(cx)[..] else { panic!("two boxes") };
        assert!(a.max_offset().x > px(0.) && b.max_offset().x > px(0.));
        // (the second scrolled, so its bar shows; the wheel on its padding, which is the box's too)
        cx.simulate_event(ScrollEvent {
            position: b.bounds().origin + point(px(3.), px(3.)), delta: ScrollDelta::Pixels(point(px(-20.), px(0.))),
            modifiers: Modifiers::default(), touch_phase: TouchPhase::Moved, ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!((a.offset().x, b.offset().x), (px(0.), px(-20.)));
        // (pressed at the last line's foot: not the bar)
        let foot = b.bounds().bottom();
        cx.simulate_click(point(px(250.), foot - px(13.)), Modifiers::default());
        assert_eq!(b.offset().x, px(-20.));
        // (its bar dragged: it alone moves)
        cx.simulate_mouse_down(point(px(20.), foot - px(4.)), gpui::MouseButton::Left, Modifiers::default());
        // (a drag moves it so many times a second)
        std::thread::sleep(std::time::Duration::from_millis(20));
        cx.simulate_mouse_move(point(px(90.), foot - px(4.)), gpui::MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(point(px(90.), foot - px(4.)), gpui::MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(a.offset().x, px(0.));
        assert!(b.offset().x < px(-20.), "{:?}", b.offset());
    }

    #[gpui::test]
    fn what_is_selected_stays_as_its_box_scrolls(cx: &mut TestAppContext) {
        let (_, cx) = two(cx);
        let a = boxes(cx)[0].clone();
        let y = a.bounds().origin.y + a.bounds().size.height / 2.;
        cx.simulate_mouse_down(point(px(100.), y), gpui::MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(point(px(200.), y), gpui::MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(point(px(200.), y), gpui::MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        let selected = |cx: &mut gpui::VisualTestContext| {
            let id = cx.update(|window, _| window.window_handle().window_id());
            cx.update(|_, cx| crate::text::selected_text_view(id, cx))
        };
        let was = selected(cx);
        assert!(was.is_some());
        cx.simulate_event(ScrollEvent {
            position: point(px(150.), y), delta: ScrollDelta::Pixels(point(px(-60.), px(0.))),
            modifiers: Modifiers::default(), touch_phase: TouchPhase::Moved, ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(a.offset().x, px(-60.));
        assert!(selected(cx) == was);
    }

    /// Two, with find looking for words in it, its nth match the current one.
    struct Finding { nth: usize, spot: crate::text::FoundSpot }

    impl Render for Finding {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let marks = crate::text::FindMarks { words: "teen".into(), found: gpui::red(), current: gpui::blue() };
            let two = crate::text::TextView::markdown("two", TWO, window, cx).selectable(true).into_any_element();
            div().w(px(300.)).text_size(px(16.)).child(crate::text::found_in(marks, Some(self.nth), self.spot.clone(), two))
        }
    }

    #[gpui::test]
    fn the_match_found_is_brought_into_sight(cx: &mut TestAppContext) {
        cx.update(crate::init);
        set_code_wraps(false);
        let spot = crate::text::FoundSpot::default();
        let given = spot.clone();
        let (_, cx) = cx.add_window_view(|_, _| Finding { nth: 1, spot: given });
        cx.run_until_parked();
        let [a, b] = &boxes(cx)[..] else { panic!("two boxes") };
        let found = spot.borrow().clone().expect("painted");
        let inside = found.inside.expect("in a box of its own");
        assert!(found.bounds.left() > b.bounds().right());
        assert!(reveal_across(&inside, found.bounds));
        assert_eq!(a.offset().x, px(0.));
        assert!(b.offset().x < px(0.));
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let found = spot.borrow().clone().expect("painted");
        assert!(found.bounds.left() >= b.bounds().left() && found.bounds.right() <= b.bounds().right());
        assert!(!reveal_across(&inside, found.bounds));
    }

    #[gpui::test]
    fn a_reply_still_coming_keeps_its_boxes_scrolled(cx: &mut TestAppContext) {
        let (view, cx) = two(cx);
        boxes(cx)[0].set_offset(point(px(-50.), px(0.)));
        view.update(cx, |v, cx| {
            v.0 = "```\none two three four five six seven eight nine ten eleven twelve thirteen\n```\n\nand more";
            cx.notify();
        });
        cx.run_until_parked();
        cx.executor().advance_clock(std::time::Duration::from_millis(250));
        cx.run_until_parked();
        let left = boxes(cx);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].offset().x, px(-50.));
    }
}
