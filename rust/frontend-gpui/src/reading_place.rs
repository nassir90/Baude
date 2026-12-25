//! Where a chat that isn't in a gpui list (it's laid out whole: Record's reader) is being read, kept as its width
//! changes: the message at the view's top and how far through it, not the pixels scrolled, which are another part of the
//! chat once its lines are longer or shorter. Put right between the frame's layout and its drawing, so a bar sliding or
//! dragged beside it never shows it anywhere else. (Baude's chat is a list: its remeasure does this.)

use std::{cell::RefCell, rc::Rc};

use gpui::{AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, ScrollHandle, Window, px};

#[derive(Clone, Default)]
pub struct ReadingPlace {
    /// The chat last laid out in what scrolls.
    chat: Rc<RefCell<String>>,
    /// This frame's messages, laid out.
    rows: Rc<RefCell<Vec<LayoutId>>>,
}

impl ReadingPlace {
    /// A message, in order: each child of what scrolls.
    pub fn row(&self, row: impl IntoElement) -> impl IntoElement {
        Part { of: Of::Row(Rc::clone(&self.rows)), child: row.into_any_element() }
    }

    /// What scrolls (it tracks scroll) with chat's rows in it.
    pub fn around(&self, chat: &str, scroll: &ScrollHandle, child: impl IntoElement) -> impl IntoElement {
        Part { of: Of::All { place: self.clone(), chat: chat.to_owned(), scroll: scroll.clone() }, child: child.into_any_element() }
    }

    /// Laid out as bounds: the scroll changed to the same place in it, if it's not as wide as the last frame's.
    fn put(&self, chat: &str, scroll: &ScrollHandle, bounds: Bounds<Pixels>, window: &mut Window) {
        let same = self.chat.replace(chat.to_owned()) == chat;
        let (was, offset, end) = (scroll.bounds(), scroll.offset(), scroll.max_offset().y);
        // (at its very top: there still)
        if !same || was.size.width == bounds.size.width || offset.y >= px(0.) {
            return;
        }
        let y = if end + offset.y < px(1.) {
            // (at its end: there still; never past it, what scrolls sees to that)
            Pixels::MIN / 2.
        } else {
            // (its bounds are as if nothing were scrolled)
            let top = was.top() - offset.y;
            let Some((row, old)) = (0..scroll.children_count()).filter_map(|n| Some((n, scroll.bounds_for_item(n)?))).find(|(_, row)| row.bottom() > top) else { return };
            let Some(id) = self.rows.borrow().get(row).copied() else { return };
            let new = window.layout_bounds(id);
            // (between two messages: as far over the next as it was)
            let past = top - old.top();
            let past = if past > px(0.) { new.size.height * (past / old.size.height) } else { past };
            bounds.top() - new.top() - past
        };
        scroll.set_offset(gpui::point(offset.x, y));
    }
}

enum Of {
    Row(Rc<RefCell<Vec<LayoutId>>>),
    All { place: ReadingPlace, chat: String, scroll: ScrollHandle },
}

struct Part {
    of: Of,
    child: AnyElement,
}

impl IntoElement for Part {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}

impl Element for Part {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        if let Of::All { place, .. } = &self.of {
            place.rows.borrow_mut().clear();
        }
        let id = self.child.request_layout(window, cx);
        if let Of::Row(rows) = &self.of {
            rows.borrow_mut().push(id);
        }
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        if let Of::All { place, chat, scroll } = &self.of {
            place.put(chat, scroll, bounds, window);
        }
        self.child.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, InteractiveElement as _, ParentElement as _, Render, StatefulInteractiveElement as _, Styled as _, div};

    /// Ten messages, each the taller the narrower they are.
    struct Reader {
        wide: f32,
        chat: &'static str,
        place: ReadingPlace,
        scroll: ScrollHandle,
    }

    impl Render for Reader {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let tall = 200_000. / self.wide;
            let rows: Vec<_> = (0..10).map(|_| self.place.row(div().flex_shrink_0().w_full().h(px(tall)))).collect();
            let scrolls = div().id("chat").size_full().flex().flex_col().gap(px(14.)).overflow_y_scroll().track_scroll(&self.scroll).children(rows);
            div().w(px(self.wide)).h(px(300.)).child(self.place.around(self.chat, &self.scroll, scrolls))
        }
    }

    #[gpui::test]
    fn the_same_part_of_a_message_stays_at_the_top_in_the_frame_its_width_changes(cx: &mut gpui::TestAppContext) {
        let (reader, cx) = cx.add_window_view(|_, _| Reader { wide: 500., chat: "a", place: Default::default(), scroll: ScrollHandle::new() });
        let scroll = reader.read_with(cx, |r, _| r.scroll.clone());
        // (one frame each)
        let wide = |cx: &mut gpui::VisualTestContext, wide: f32| {
            reader.update(cx, |r, cx| {
                r.wide = wide;
                cx.notify();
            });
            cx.run_until_parked();
        };
        let at = || {
            let top = scroll.bounds().top() - scroll.offset().y;
            let (n, row) = (0..10).map(|n| (n, scroll.bounds_for_item(n).unwrap())).find(|(_, row)| row.bottom() > top).unwrap();
            (n, (top - row.top()) / row.size.height)
        };
        // (400 tall each and 14 between: a quarter through the fifth)
        scroll.set_offset(gpui::point(px(0.), px(-(4. * 414. + 100.))));
        wide(cx, 500.);
        assert_eq!(at(), (4, 0.25));
        // (a bar sliding, frame after frame, and back)
        for w in [480., 440., 390., 350., 420., 500.] {
            wide(cx, w);
            let (n, through) = at();
            assert!(n == 4 && (through - 0.25).abs() < 0.01, "{w}: {n} {through}");
        }
        // (scrolled since: from there)
        scroll.set_offset(gpui::point(px(0.), px(-(6. * 414. + 200.))));
        wide(cx, 400.);
        let (n, through) = at();
        assert!(n == 6 && (through - 0.5).abs() < 0.01, "{n} {through}");
        // (at its end, still there; at its top too)
        scroll.set_offset(gpui::point(px(0.), -scroll.max_offset().y));
        wide(cx, 300.);
        assert!((scroll.max_offset().y + scroll.offset().y).abs() < px(1.), "{:?} of {:?}", scroll.offset(), scroll.max_offset());
        scroll.set_offset(gpui::point(px(0.), px(0.)));
        wide(cx, 500.);
        assert_eq!(scroll.offset().y, px(0.));
        // (another chat in the same place: none of this one's)
        scroll.set_offset(gpui::point(px(0.), px(-1000.)));
        reader.update(cx, |r, _| r.chat = "b");
        wide(cx, 400.);
        assert_eq!(scroll.offset().y, px(-1000.));
    }
}
